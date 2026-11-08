use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::os::windows::{io::AsRawHandle, process::CommandExt};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
pub const FILE_LIMIT: u64 = 32 * 1024 * 1024;
const TEXT_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub struct Extraction {
    pub state: String,
    pub text: String,
    pub reason: String,
}
impl Extraction {
    pub fn error(reason: impl ToString) -> Self {
        Self {
            state: "failed".into(),
            text: String::new(),
            reason: reason.to_string(),
        }
    }
}
fn document(path: &Path, dll: &Path) -> Result<String> {
    ensure!(
        std::fs::metadata(path)?.len() <= FILE_LIMIT,
        "文件超过 32 MiB 正文提取限制"
    );
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "txt" => {
            let data = std::fs::read(path)?;
            if data.starts_with(&[0xff, 0xfe]) || data.starts_with(&[0xfe, 0xff]) {
                let codec = if data[0] == 0xff {
                    encoding_rs::UTF_16LE
                } else {
                    encoding_rs::UTF_16BE
                };
                let (text, _, bad) = codec.decode(&data[2..]);
                ensure!(!bad, "UTF-16 编码无效");
                return Ok(text.into_owned());
            }
            let text = std::str::from_utf8(&data)
                .context("TXT 编码不明，请另存为 UTF-8 或带 BOM 的 UTF-16")?;
            ensure!(!text.contains('\0'), "TXT 含二进制内容或缺少 UTF-16 BOM");
            Ok(text.trim_start_matches('\u{feff}').to_owned())
        }
        "docx" => {
            let mut zip = zip::ZipArchive::new(File::open(path)?).context("DOCX 压缩包损坏")?;
            let entry = zip
                .by_name("word/document.xml")
                .context("DOCX 缺少正文 XML")?;
            ensure!(entry.size() <= 8 * 1024 * 1024, "DOCX 解压正文超过 8 MiB");
            let mut xml = String::new();
            entry.take(8 * 1024 * 1024 + 1).read_to_string(&mut xml)?;
            ensure!(xml.len() <= 8 * 1024 * 1024, "DOCX 解压正文超限");
            let doc = roxmltree::Document::parse(&xml).context("DOCX 正文 XML 无效")?;
            let mut text = String::new();
            for p in doc
                .descendants()
                .filter(|n| n.is_element() && n.tag_name().name() == "p")
            {
                for n in p.descendants().filter(|n| n.is_element()) {
                    match n.tag_name().name() {
                        "t" => text.push_str(n.text().unwrap_or("")),
                        "tab" => text.push('\t'),
                        "br" => text.push('\n'),
                        _ => {}
                    }
                }
                text.push('\n');
                ensure!(text.len() <= TEXT_LIMIT, "提取文字超过 2 MiB");
            }
            Ok(text)
        }
        "pdf" => {
            use pdfium_render::prelude::*;
            let bindings = Pdfium::bind_to_library(dll)?;
            let pdfium = Pdfium::new(bindings);
            let doc = pdfium
                .load_pdf_from_file(path, None)
                .context("PDF 损坏、加密或无法解析")?;
            ensure!(doc.pages().len() <= 2000, "PDF 超过 2000 页");
            let mut text = String::new();
            for page in doc.pages().iter() {
                text.push_str(&page.text()?.all());
                text.push('\n');
                ensure!(text.len() <= TEXT_LIMIT, "提取文字超过 2 MiB");
            }
            Ok(text)
        }
        _ => anyhow::bail!("此格式仅支持文件名检索"),
    }
}
pub fn parse(path: &Path, dll: &Path) -> Extraction {
    if !matches!(
        path.extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "txt" | "docx" | "pdf"
    ) {
        return Extraction {
            state: "unsupported".into(),
            text: String::new(),
            reason: "此格式仅支持文件名检索".into(),
        };
    }
    match document(path, dll) {
        Ok(text) if text.len() > TEXT_LIMIT => Extraction::error("提取文字超过 2 MiB"),
        Ok(text) if text.trim().is_empty() => Extraction {
            state: "unsupported".into(),
            text: String::new(),
            reason: "未提取到文字，扫描 PDF 未启用 OCR".into(),
        },
        Ok(text) => Extraction {
            state: "indexed".into(),
            text,
            reason: String::new(),
        },
        Err(e) => Extraction::error(format!("{e:#}")),
    }
}
pub fn worker_main() {
    let result = (|| -> Result<Extraction> {
        let mut input = String::new();
        std::io::stdin().take(32768).read_to_string(&mut input)?;
        let (path, dll): (std::path::PathBuf, std::path::PathBuf) = serde_json::from_str(&input)?;
        Ok(parse(&path, &dll))
    })()
    .unwrap_or_else(Extraction::error);
    let _ = serde_json::to_writer(std::io::stdout(), &result);
}
struct Job(windows_sys::Win32::Foundation::HANDLE);
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
fn job(child: &std::process::Child) -> Result<Job> {
    use windows_sys::Win32::System::JobObjects::*;
    let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    ensure!(!handle.is_null(), "无法创建受限解析进程");
    let job = Job(handle);
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    info.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    info.ProcessMemoryLimit = 384 * 1024 * 1024;
    ensure!(
        unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as _,
                std::mem::size_of_val(&info) as u32,
            )
        } != 0,
        "无法设置解析内存限制"
    );
    ensure!(
        unsafe { AssignProcessToJobObject(handle, child.as_raw_handle()) } != 0,
        "无法隔离解析进程"
    );
    Ok(job)
}
pub fn isolated(exe: &Path, path: &Path, dll: &Path, timeout: Duration) -> Result<Extraction> {
    let mut child = Command::new(exe)
        .arg("--extract-document")
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let job = match job(&child) {
        Ok(j) => j,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
    };
    let result = (|| -> Result<Extraction> {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&(path, dll))?)?;
        let stdout = child.stdout.take().unwrap();
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            stdout
                .take((TEXT_LIMIT * 6 + 16384) as u64)
                .read_to_end(&mut bytes)
                .map(|_| bytes)
        });
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break Some(status);
            }
            if start.elapsed() > timeout {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(30));
        };
        let output = reader
            .join()
            .map_err(|_| anyhow::anyhow!("解析输出读取失败"))??;
        ensure!(
            status.context("解析超过 15 秒，已中止")?.success(),
            "解析器异常退出或超过内存限制"
        );
        let response: Extraction = serde_json::from_slice(&output).context("解析结果无效")?;
        ensure!(response.text.len() <= TEXT_LIMIT, "提取文字超限");
        Ok(response)
    })();
    let _ = child.kill();
    let _ = child.wait();
    drop(job);
    result
}
