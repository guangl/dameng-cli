use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use tempfile::TempPath;

pub fn require_program(path: &Path, message: std::fmt::Arguments<'_>) -> Result<()> {
    let metadata = fs::metadata(path).with_context(|| message.to_string())?;
    ensure!(metadata.is_file(), "{message}");
    Ok(())
}

// Source files can be non-executable. Only a program we keep or activate
// must be runnable at its final location.
pub(super) fn require_executable(path: &Path, id: &str) -> Result<()> {
    require_program(
        path,
        format_args!("找不到 {id} 的可执行文件 {}", path.display()),
    )?;
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let name = CString::new(path.as_os_str().as_bytes())?;
        // SAFETY: name is a live NUL-terminated filesystem path.
        if unsafe { libc::access(name.as_ptr(), libc::X_OK) } != 0 {
            return Err(std::io::Error::last_os_error()).with_context(|| {
                format!(
                    "{id} 的程序缺少执行权限，请检查 {} 的权限后重试",
                    path.display()
                )
            });
        }
    }
    Ok(())
}

pub(super) fn temporary_program(plugins: &Path) -> Result<TempPath> {
    Ok(tempfile::Builder::new()
        .prefix("plugin-")
        .suffix(std::env::consts::EXE_SUFFIX)
        .tempfile_in(plugins)?
        .into_temp_path())
}

pub(super) fn executable_name(path: &Path) -> Result<String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .context("无法读取暂存插件的程序文件名")
}

pub(super) fn discard(path: PathBuf) {
    if let Err(e) = fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        crate::runtime::diagnostics::warn(
            anyhow::Error::from(e).context(format!("旧程序 {} 清理失败", path.display())),
        );
    }
}
