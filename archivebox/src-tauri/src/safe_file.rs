//! Windows handle-based checks: lock directory ancestors against rename and
//! publish the exact verified file handle with ReplaceIfExists = FALSE.
use anyhow::{bail, ensure, Context, Result};
use std::{
    ffi::OsStr,
    fs::{File, OpenOptions},
    io,
    mem::{offset_of, size_of, zeroed},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, Prefix},
};
use windows_sys::Win32::Storage::FileSystem::*;

const REPARSE: u32 = FILE_ATTRIBUTE_REPARSE_POINT;
pub fn name_ok(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_uppercase();
    !name.is_empty()
        && !name.ends_with([' ', '.'])
        && !name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c))
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|s| s.len() > 0 && "123456789¹²³".chars().any(|c| s == c.to_string()))
        })
}
fn info(file: &File) -> Result<BY_HANDLE_FILE_INFORMATION> {
    let mut i = unsafe { zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut i) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(i)
}
pub fn identity(f: &File) -> Result<String> {
    let i = info(f)?;
    Ok(format!(
        "{:08x}:{:08x}{:08x}",
        i.dwVolumeSerialNumber, i.nFileIndexHigh, i.nFileIndexLow
    ))
}
pub fn dirs(path: &Path) -> Result<Vec<File>> {
    let mut comps = path.components();
    ensure!(
        matches!(comps.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
            && matches!(comps.next(), Some(Component::RootDir)),
        "请选择本机盘符下的绝对路径"
    );
    for c in comps {
        ensure!(
            matches!(c,Component::Normal(n) if n.to_str().is_some_and(name_ok)),
            "路径包含非法分量"
        );
    }
    let mut handles = Vec::new();
    for p in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let f = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(p)
            .with_context(|| format!("无法访问目录 {}", p.display()))?;
        let attr = info(&f)?.dwFileAttributes;
        ensure!(
            attr & REPARSE == 0 && attr & FILE_ATTRIBUTE_DIRECTORY != 0,
            "目录含链接或重解析点"
        );
        handles.push(f);
    }
    Ok(handles)
}
pub fn regular(p: &Path, delete_access: bool) -> Result<File> {
    let f = OpenOptions::new()
        .access_mode(0x80000000 | if delete_access { 0x10000 } else { 0 })
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(p)?;
    ensure!(
        info(&f)?.dwFileAttributes & (REPARSE | FILE_ATTRIBUTE_DIRECTORY) == 0,
        "仅支持普通文件，不能投放目录或链接"
    );
    Ok(f)
}
pub fn new_temp(p: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .access_mode(0xc0010000)
        .share_mode(FILE_SHARE_READ)
        .create_new(true)
        .write(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(p)?)
}
pub fn remove_on_close(f: &File) -> Result<()> {
    let flag = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            f.as_raw_handle(),
            FileDispositionInfo,
            &flag as *const _ as _,
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        bail!(io::Error::last_os_error());
    }
    Ok(())
}
pub fn publish(f: &File, path: &Path) -> io::Result<()> {
    let name: Vec<u16> = path.as_os_str().encode_wide().collect();
    let len = offset_of!(FILE_RENAME_INFO, FileName) + name.len() * 2;
    let mut buf = vec![0usize; (len + 2).div_ceil(size_of::<usize>())];
    unsafe {
        let ptr = buf.as_mut_ptr() as *mut FILE_RENAME_INFO;
        (*ptr).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*ptr).FileName).cast(),
            name.len(),
        );
        if SetFileInformationByHandle(f.as_raw_handle(), FileRenameInfo, ptr.cast(), len as u32)
            == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
pub fn available(p: &OsStr) -> Result<u64> {
    let wide: Vec<u16> = p.encode_wide().chain([0]).collect();
    let mut n = 0;
    if unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut n,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        bail!(io::Error::last_os_error())
    }
    Ok(n)
}

pub fn mutable_dir(path: &Path) -> Result<File> {
    let f = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | 0x10000)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let attr = info(&f)?.dwFileAttributes;
    ensure!(
        attr & REPARSE == 0 && attr & FILE_ATTRIBUTE_DIRECTORY != 0,
        "不是可管理的普通分类目录"
    );
    Ok(f)
}

pub fn open_document(path: &Path) -> Result<()> {
    use windows_sys::Win32::UI::Shell::{AssocIsDangerous, ShellExecuteW};
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .context("此文件没有扩展名，请在资源管理器中定位")?;
    let association: Vec<u16> = format!(".{ext}").encode_utf16().chain([0]).collect();
    ensure!(
        unsafe { AssocIsDangerous(association.as_ptr()) } == 0,
        "Windows 将此类型标为可执行或高风险，请使用「定位」后自行打开"
    );
    let verb: Vec<u16> = "open".encode_utf16().chain([0]).collect();
    let file: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    let result = result as isize;
    ensure!(result > 32, "系统未能打开文档，错误码 {result}");
    Ok(())
}

pub fn reveal_document(path: &Path) -> Result<()> {
    use windows_sys::Win32::{
        System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED},
        UI::Shell::{ILCreateFromPathW, SHOpenFolderAndSelectItems},
    };
    let init = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    // A thread already initialized in another COM mode may still use the Shell API.
    ensure!(
        init >= 0 || init as u32 == 0x80010106,
        "无法初始化 Windows Shell"
    );
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let result = (|| {
        let pidl = unsafe { ILCreateFromPathW(wide.as_ptr()) };
        ensure!(!pidl.is_null(), "无法定位此路径");
        let status = unsafe { SHOpenFolderAndSelectItems(pidl, 0, std::ptr::null(), 0) };
        unsafe { CoTaskMemFree(pidl.cast()) };
        ensure!(status >= 0, "资源管理器定位失败，错误码 {status}");
        Ok(())
    })();
    if init >= 0 {
        unsafe { CoUninitialize() }
    }
    result
}
