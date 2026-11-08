//! Windows Credential Manager storage for the user's DeepSeek API key.
//!
//! The key never enters SQLite, the log directory, exports or the UI beyond a
//! mask; only this module reads the raw secret.

use anyhow::{bail, ensure, Result};
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

const TARGET: &str = "ArchiveBox/DeepSeek";
const ERROR_NOT_FOUND: u32 = 1168;
const USER: &str = "ArchiveBox";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn save(secret: &str) -> Result<()> {
    save_at(TARGET, secret)
}

pub fn load() -> Result<Option<String>> {
    load_at(TARGET)
}

pub fn delete() -> Result<()> {
    delete_at(TARGET)
}

pub fn save_at(target_name: &str, secret: &str) -> Result<()> {
    ensure!(!secret.is_empty(), "API Key 不能为空");
    ensure!(
        target_name.starts_with("ArchiveBox/"),
        "凭据名称必须以 ArchiveBox/ 开头"
    );
    let mut target = wide(target_name);
    let mut user = wide(USER);
    let mut blob = secret.as_bytes().to_vec();
    let credential = CREDENTIALW {
        Flags: 0,
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        Comment: std::ptr::null_mut(),
        LastWritten: unsafe { std::mem::zeroed() },
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: std::ptr::null_mut(),
        TargetAlias: std::ptr::null_mut(),
        UserName: user.as_mut_ptr(),
    };
    let ok = unsafe { CredWriteW(&credential, 0) };
    if ok == 0 {
        bail!(
            "无法写入 Windows 凭据管理器（错误 {}）",
            unsafe { GetLastError() }
        );
    }
    Ok(())
}

pub fn load_at(target_name: &str) -> Result<Option<String>> {
    let target = wide(target_name);
    let mut pointer: *mut CREDENTIALW = std::ptr::null_mut();
    let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut pointer) };
    if ok == 0 {
        let code = unsafe { GetLastError() };
        if code == ERROR_NOT_FOUND {
            return Ok(None);
        }
        bail!("无法读取 Windows 凭据管理器（错误 {code}）");
    }
    if pointer.is_null() {
        return Ok(None);
    }
    let credential = unsafe { &*pointer };
    let bytes = unsafe {
        std::slice::from_raw_parts(credential.CredentialBlob, credential.CredentialBlobSize as usize)
    };
    let text = String::from_utf8_lossy(bytes).trim().to_owned();
    unsafe { CredFree(pointer.cast()) };
    Ok(if text.is_empty() { None } else { Some(text) })
}

pub fn delete_at(target_name: &str) -> Result<()> {
    let target = wide(target_name);
    let ok = unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
    if ok == 0 {
        let code = unsafe { GetLastError() };
        if code != ERROR_NOT_FOUND {
            bail!("无法删除已保存的 API Key（错误 {code}）");
        }
    }
    Ok(())
}
