//! Keep dm diagnostic identifiers separate from child status and platform errno.
use std::fmt;
use std::io::{self, ErrorKind, Write};
use std::process::ExitStatus;

use anyhow::{Context, Result};

#[derive(Debug)]
pub struct StdoutFailure;

impl fmt::Display for StdoutFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("写入标准输出失败")
    }
}

pub fn output(args: fmt::Arguments<'_>) -> Result<()> {
    io::stdout().lock().write_fmt(args).context(StdoutFailure)
}

macro_rules! outln {
    ($($arg:tt)*) => {
        $crate::runtime::diagnostics::output(format_args!("{}\n", format_args!($($arg)*)))
    };
}

pub(crate) use outln;

#[derive(Debug)]
pub struct CurlFailure(pub ExitStatus);

impl fmt::Display for CurlFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "curl {}", self.0)
    }
}

impl std::error::Error for CurlFailure {}

fn io_hint(error: &io::Error) -> (&'static str, &'static str) {
    use ErrorKind::*;
    #[cfg(windows)]
    match error.raw_os_error() {
        Some(23 | 29 | 30 | 1117) => return DEVICE_ERROR,
        Some(32 | 33) => return ("DM-IO-BUSY", "文件被占用或锁定。等占用任务结束后重试。"),
        Some(19) => {
            return (
                "DM-IO-READONLY",
                "卷或介质有写保护。检查挂载状态或改用可写目录。",
            );
        }
        Some(39 | 112) => {
            return (
                "DM-IO-SPACE",
                "存储空间不足。检查临时目录和目标卷的可用空间。",
            );
        }
        Some(193) => {
            return (
                "DM-IO-EXEC",
                "无法执行该程序。核对操作系统、CPU 架构和二进制格式。",
            );
        }
        _ => (),
    }
    match error.kind() {
        StorageFull => (
            "DM-IO-SPACE",
            "存储空间不足。检查报错路径所在卷的空间和可用 inode，释放空间后重试。",
        ),
        QuotaExceeded => (
            "DM-IO-QUOTA",
            "存储配额已满。检查当前账号或共享目录的配额。",
        ),
        ReadOnlyFilesystem => (
            "DM-IO-READONLY",
            "文件系统只读。检查挂载状态或改用可写目录。",
        ),
        FileTooLarge => (
            "DM-IO-SIZE",
            "文件超过大小限制。检查目标卷的单文件上限和进程限额。",
        ),
        PermissionDenied => (
            "DM-IO-ACCESS",
            "访问被拒绝。检查当前账号对文件及父目录的权限和系统访问策略。",
        ),
        NotFound => (
            "DM-IO-MISSING",
            "找不到文件或目录。核对路径、链接目标；启动外部工具时检查 PATH。",
        ),
        NotADirectory | IsADirectory => (
            "DM-IO-PATH",
            "路径类型不符。检查哪一级应为目录、哪一级应为文件。",
        ),
        AlreadyExists => (
            "DM-IO-EXISTS",
            "目标已存在。核实已有文件，选择新的输出名称。",
        ),
        BrokenPipe => (
            "DM-IO-PIPE",
            "管道读端已关闭。让下游读取完整输出，或单独运行命令。",
        ),
        WouldBlock | ResourceBusy | ExecutableFileBusy => (
            "DM-IO-BUSY",
            "资源正在使用。等占用文件或锁的任务完成后重试。",
        ),
        StaleNetworkFileHandle => (
            "DM-IO-STALE",
            "共享文件句柄已失效。核实网络挂载状态，再重新打开路径。",
        ),
        InvalidData => (
            "DM-IO-DATA",
            "读取的数据无效。核对输入文件的格式、完整性及编码。",
        ),
        OutOfMemory => ("DM-IO-MEMORY", "内存不足。检查进程内存限制及系统可用内存。"),
        #[cfg(unix)]
        _ if error.raw_os_error() == Some(libc::EIO) => DEVICE_ERROR,
        #[cfg(unix)]
        _ if matches!(error.raw_os_error(), Some(libc::ENAMETOOLONG | libc::ELOOP)) => (
            "DM-IO-PATH",
            "路径过长或链接层数过多。检查名称长度及符号链接目标。",
        ),
        #[cfg(unix)]
        _ if error.raw_os_error() == Some(libc::ENOEXEC) => (
            "DM-IO-EXEC",
            "无法执行该程序。核对操作系统、CPU 架构和二进制格式。",
        ),
        #[cfg(target_os = "macos")]
        _ if error.raw_os_error() == Some(libc::EBADARCH) => {
            ("DM-IO-EXEC", "程序架构不兼容。请使用匹配本机 CPU 的构建。")
        }
        #[cfg(unix)]
        _ if error.raw_os_error() == Some(libc::ENOLCK) => (
            "DM-IO-BUSY",
            "无法取得文件锁。检查并发操作和文件系统锁支持。",
        ),
        #[cfg(unix)]
        _ if matches!(error.raw_os_error(), Some(libc::EMFILE | libc::ENFILE)) => (
            "DM-IO-HANDLES",
            "打开的文件过多。检查文件描述符限额和并发任务。",
        ),
        _ => (
            "DM-IO-OTHER",
            "系统操作失败。按下方原始原因、路径和系统码排查。",
        ),
    }
}

const DEVICE_ERROR: (&str, &str) = (
    "DM-IO-DEVICE",
    "设备读写故障。暂停向该卷写入，检查存储日志和设备连接，保全可读数据。",
);

/// Leave the native error chain intact, including paths and localized OS messages.
pub fn describe(error: &anyhow::Error) -> String {
    let hint = if let Some(io) = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<io::Error>())
    {
        Some(io_hint(io))
    } else if let Some(curl) = error.downcast_ref::<CurlFailure>() {
        let hint = match curl.0.code() {
            Some(5..=7 | 28) => "检查代理、DNS、连接和超时信息。",
            Some(22) => "按 HTTP 状态核对仓库访问权限、标签和限流信息。",
            Some(23) => "下载写入失败。检查本地临时目录的空间、配额和权限。",
            Some(35 | 60 | 77) => "检查 TLS、信任链及 CA 文件配置。",
            _ => "核对下载地址和 curl 的原始状态。",
        };
        Some(("DM-CURL", hint))
    } else if error.chain().any(|cause| cause.is::<duckdb::Error>()) {
        Some((
            "DM-CATALOG",
            "插件数据库操作失败。按数据库返回的原因检查数据目录、文件状态及占用情况。",
        ))
    } else {
        None
    };
    match hint {
        Some((code, hint)) => format!("[{code}] {hint}\n{error:#}"),
        None => format!("{error:#}"),
    }
}

pub fn stderr(message: fmt::Arguments<'_>) {
    let _ = writeln!(io::stderr().lock(), "{message}");
}

pub fn warn(error: anyhow::Error) {
    let message = describe(&error);
    log::warn!("{message}");
    stderr(format_args!("{message}"));
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn system_errors_keep_native_reason_and_use_distinct_dm_codes() {
        for (errno, code) in [
            (libc::ENOSPC, "DM-IO-SPACE"),
            (libc::EROFS, "DM-IO-READONLY"),
            (libc::EIO, "DM-IO-DEVICE"),
            (libc::EDQUOT, "DM-IO-QUOTA"),
            (libc::EFBIG, "DM-IO-SIZE"),
            (libc::ENOTDIR, "DM-IO-PATH"),
            (libc::EEXIST, "DM-IO-EXISTS"),
            (libc::EPIPE, "DM-IO-PIPE"),
            (libc::ESTALE, "DM-IO-STALE"),
            (libc::ENOMEM, "DM-IO-MEMORY"),
            (libc::ELOOP, "DM-IO-PATH"),
            (libc::ENOEXEC, "DM-IO-EXEC"),
            #[cfg(target_os = "macos")]
            (libc::EBADARCH, "DM-IO-EXEC"),
            (libc::ENOLCK, "DM-IO-BUSY"),
            (libc::EMFILE, "DM-IO-HANDLES"),
            (libc::EINVAL, "DM-IO-OTHER"),
        ] {
            let cause = io::Error::from_raw_os_error(errno);
            let native = cause.to_string();
            let message = describe(&anyhow::Error::from(cause).context("写入导出文件"));
            assert!(message.starts_with(&format!("[{code}]")));
            assert!(message.contains("写入导出文件") && message.contains(&native));
        }
    }

    #[test]
    fn output_and_encoding_errors_preserve_context() {
        let pipe =
            anyhow::Error::from(io::Error::from(ErrorKind::BrokenPipe)).context(StdoutFailure);
        let message = describe(&pipe);
        assert!(message.starts_with("[DM-IO-PIPE]") && message.contains("写入标准输出失败"));
        let invalid = io::Error::new(ErrorKind::InvalidData, "non-UTF8 manifest");
        let message = describe(&invalid.into());
        assert!(message.starts_with("[DM-IO-DATA]") && message.contains("non-UTF8 manifest"));
    }

    #[test]
    fn curl_failures_preserve_status_and_suggest_the_right_remedy() {
        use std::os::unix::process::ExitStatusExt;
        for (code, hint) in [
            (6, "DNS"),
            (28, "超时"),
            (22, "HTTP"),
            (23, "写入"),
            (60, "TLS"),
            (1, "下载地址"),
        ] {
            let status = ExitStatus::from_raw(code << 8);
            let message = describe(&anyhow::Error::new(CurlFailure(status)));
            assert!(
                message.starts_with("[DM-CURL]")
                    && message.contains(hint)
                    && message.contains(&status.to_string()),
                "{message}"
            );
        }
    }
}
