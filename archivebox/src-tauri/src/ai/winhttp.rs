//! Minimal blocking HTTPS client built on the Windows WinHTTP stack.
//!
//! The application only ever talks to one JSON endpoint, so a full HTTP crate is
//! unnecessary: WinHTTP gives system TLS, proxy configuration and hard timeouts
//! without pulling new dependencies into the build.
//!
//! WinHTTP's own receive timeout is not reliable for a server that accepts the
//! connection and then stays silent, so a watchdog thread enforces the total
//! deadline and cancellation by closing the request handle.

use std::ffi::c_void;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
    WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};

const ERROR_WINHTTP_TIMEOUT: u32 = 12002;
const ERROR_WINHTTP_OPERATION_CANCELLED: u32 = 12017;
const MAX_BODY: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy)]
pub struct Timeouts {
    pub connect_ms: i32,
    pub send_ms: i32,
    pub receive_ms: i32,
    pub total_ms: u64,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect_ms: 8_000,
            send_ms: 15_000,
            receive_ms: 20_000,
            total_ms: 90_000,
        }
    }
}

#[derive(Debug)]
pub enum HttpError {
    Status(u16, String),
    Timeout,
    Cancelled,
    TooLarge,
    Network(String),
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Status(code, detail) => match *code {
                401 => write!(f, "API Key 无效或已撤销（HTTP 401）"),
                402 => write!(f, "DeepSeek 账户余额不足（HTTP 402）"),
                429 => write!(f, "请求过于频繁，请稍后重试（HTTP 429）"),
                other => write!(f, "服务返回错误 HTTP {other}{detail}"),
            },
            Self::Timeout => write!(f, "请求超时，请检查网络后重试"),
            Self::Cancelled => write!(f, "请求已取消"),
            Self::TooLarge => write!(f, "服务返回内容过大，已中止"),
            Self::Network(detail) => write!(f, "无法连接 DeepSeek 服务：{detail}"),
        }
    }
}

pub struct Target {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

/// Parses `https://api.deepseek.com/v1`-style bases into a request target.
pub fn parse_target(url: &str) -> Result<Target, String> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| "服务地址必须以 https:// 或 http:// 开头".to_owned())?;
    let secure = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        other => return Err(format!("不支持的服务协议：{other}")),
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err("服务地址格式无效".into());
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (
            h,
            p.parse::<u16>()
                .map_err(|_| "服务地址端口无效".to_owned())?,
        ),
        None => (authority, if secure { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err("服务地址缺少主机名".into());
    }
    let path = format!("{path}/chat/completions").replace("//chat", "/chat");
    Ok(Target {
        secure,
        host: host.to_owned(),
        port,
        path,
    })
}

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

struct Handle(*mut c_void);

impl Handle {
    fn check(self, what: &str) -> Result<Self, HttpError> {
        if self.0.is_null() {
            Err(last_error(what))
        } else {
            Ok(self)
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

/// Handle whose close is shared with the watchdog thread; closing twice is
/// suppressed so the watchdog and the owning task cannot race.
struct Request {
    pointer: *mut c_void,
    closed: AtomicBool,
}

unsafe impl Send for Request {}
unsafe impl Sync for Request {}

impl Request {
    fn close(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            unsafe { WinHttpCloseHandle(self.pointer) };
        }
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.close();
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn last_error(what: &str) -> HttpError {
    let code = unsafe { GetLastError() };
    match code {
        ERROR_WINHTTP_TIMEOUT => HttpError::Timeout,
        ERROR_WINHTTP_OPERATION_CANCELLED => HttpError::Cancelled,
        other => HttpError::Network(format!("{what}（WinHTTP {other}）")),
    }
}

/// Performs one POST and returns the status line plus the full body.
pub fn post(
    target: &Target,
    headers: &[(String, String)],
    body: &[u8],
    timeouts: &Timeouts,
    cancel: &Arc<AtomicBool>,
) -> Result<Response, HttpError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(HttpError::Cancelled);
    }
    let loopback = matches!(target.host.as_str(), "127.0.0.1" | "localhost" | "[::1]");
    let access = if loopback {
        WINHTTP_ACCESS_TYPE_NO_PROXY
    } else {
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
    };
    let agent = wide("ArchiveBox/0.5");
    let mut session = Handle(unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            access,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    });
    if session.0.is_null() && !loopback {
        // Automatic proxy discovery is unavailable on very old builds.
        session = Handle(unsafe {
            WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        });
    }
    let session = session.check("无法初始化网络会话")?;
    unsafe {
        WinHttpSetTimeouts(
            session.0,
            timeouts.connect_ms,
            timeouts.connect_ms,
            timeouts.send_ms,
            timeouts.receive_ms,
        );
    }

    let host = wide(&target.host);
    let connect = Handle(unsafe { WinHttpConnect(session.0, host.as_ptr(), target.port, 0) })
        .check("无法连接服务主机")?;
    let verb = wide("POST");
    let path = wide(&target.path);
    let flags = if target.secure { WINHTTP_FLAG_SECURE } else { 0 };
    let raw = unsafe {
        WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            path.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        )
    };
    if raw.is_null() {
        return Err(last_error("无法创建请求"));
    }
    let request = Arc::new(Request {
        pointer: raw,
        closed: AtomicBool::new(false),
    });
    unsafe {
        WinHttpSetTimeouts(
            raw,
            timeouts.connect_ms,
            timeouts.connect_ms,
            timeouts.send_ms,
            timeouts.receive_ms,
        );
    }

    let deadline = Instant::now() + Duration::from_millis(timeouts.total_ms);
    let fail = |what: &str| -> HttpError {
        if cancel.load(Ordering::SeqCst) {
            HttpError::Cancelled
        } else if Instant::now() >= deadline {
            HttpError::Timeout
        } else {
            last_error(what)
        }
    };

    let watch = request.clone();
    let watching = cancel.clone();
    let watchdog = std::thread::spawn(move || {
        while !watch.closed.load(Ordering::SeqCst) {
            if watching.load(Ordering::SeqCst) || Instant::now() >= deadline {
                watch.close();
                return;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    });

    let header_block = if headers.is_empty() {
        String::new()
    } else {
        let mut text = headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}\r\n"))
            .collect::<String>();
        text.push('\0');
        text
    };
    let header_wide: Vec<u16> = header_block.encode_utf16().collect();
    let (header_ptr, header_len) = if headers.is_empty() {
        (std::ptr::null(), 0)
    } else {
        (header_wide.as_ptr(), u32::MAX)
    };
    let sent = unsafe {
        WinHttpSendRequest(
            raw,
            header_ptr,
            header_len,
            body.as_ptr().cast(),
            u32::try_from(body.len()).unwrap_or(u32::MAX),
            u32::try_from(body.len()).unwrap_or(u32::MAX),
            0,
        )
    };
    if sent == 0 {
        let error = fail("发送请求失败");
        request.close();
        let _ = watchdog.join();
        return Err(error);
    }
    if unsafe { WinHttpReceiveResponse(raw, std::ptr::null_mut()) } == 0 {
        let error = fail("等待服务响应失败");
        request.close();
        let _ = watchdog.join();
        return Err(error);
    }

    let mut status: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            raw,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&mut status as *mut u32).cast(),
            &mut len,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        let error = fail("无法读取响应状态");
        request.close();
        let _ = watchdog.join();
        return Err(error);
    }

    let mut body_out = Vec::new();
    let mut chunk = vec![0u8; 32 * 1024];
    loop {
        if cancel.load(Ordering::SeqCst) {
            request.close();
            let _ = watchdog.join();
            return Err(HttpError::Cancelled);
        }
        let mut read: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(
                raw,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )
        };
        if ok == 0 {
            let error = fail("读取响应失败");
            request.close();
            let _ = watchdog.join();
            return Err(error);
        }
        if read == 0 {
            break;
        }
        body_out.extend_from_slice(&chunk[..read as usize]);
        if body_out.len() > MAX_BODY {
            request.close();
            let _ = watchdog.join();
            return Err(HttpError::TooLarge);
        }
    }
    request.close();
    let _ = watchdog.join();

    if status >= 400 {
        let text: String = String::from_utf8_lossy(&body_out).chars().take(300).collect();
        return Err(HttpError::Status(status as u16, format!("：{text}")));
    }
    Ok(Response {
        status: status as u16,
        body: body_out,
    })
}
