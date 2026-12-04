use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use tempfile::TempPath;
use tokio::process::Command;

use crate::catalog::PluginInfo;
use crate::runtime::checksum;

async fn read_info(path: &Path) -> Result<PluginInfo> {
    log::trace!("读取插件元数据 {}", path.display());
    let mut cmd = Command::new(tokio::fs::canonicalize(path).await?);
    cmd.kill_on_drop(true).arg("--dameng-plugin-info");
    let output = tokio::time::timeout(std::time::Duration::from_secs(5), cmd.output())
        .await
        .with_context(|| format!("插件元数据探测超时（5 秒）：{}", path.display()))?
        .context("无法启动插件，请使用本平台编译的 Rust 可执行文件")?;
    ensure!(
        output.status.success(),
        "插件元数据命令失败（{}）：{}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let document = std::str::from_utf8(&output.stdout).context("插件元数据需要 UTF-8")?;
    let info: PluginInfo = if document.trim_start().starts_with('{') {
        serde_json::from_str(document).context("无效的插件元数据（JSON）")?
    } else {
        toml::from_str(document).context("无效的插件元数据（TOML）")?
    };
    info.validate_fields()?;
    Ok(info)
}

pub fn require_program(path: &Path, message: std::fmt::Arguments<'_>) -> Result<()> {
    let metadata = fs::metadata(path).with_context(|| message.to_string())?;
    ensure!(metadata.is_file(), "{message}");
    Ok(())
}

// A downloaded binary may lack execute permission or live on a noexec mount.
// Probe those through the same private executable copy used during installation.
pub async fn source_info(plugins: &Path, path: &Path) -> Result<PluginInfo> {
    require_program(path, format_args!("找不到插件程序 {}", path.display()))?;
    match read_info(path).await {
        Err(err)
            if err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) =>
        {
            Ok(Candidate::prepare(plugins, path).await?.info)
        }
        result => result,
    }
}

pub(super) fn temporary_program(plugins: &Path) -> Result<TempPath> {
    Ok(tempfile::Builder::new()
        .prefix("plugin-")
        .suffix(std::env::consts::EXE_SUFFIX)
        .tempfile_in(plugins)?
        .into_temp_path())
}

pub struct Candidate {
    pub(super) path: TempPath,
    pub info: PluginInfo,
}

impl Candidate {
    pub async fn prepare(plugins: &Path, path: &Path) -> Result<Self> {
        Self::prepare_checked(plugins, path, None).await
    }

    pub async fn prepare_checked(
        plugins: &Path,
        path: &Path,
        expected: Option<&str>,
    ) -> Result<Self> {
        require_program(path, format_args!("找不到插件程序 {}", path.display()))?;
        tokio::fs::create_dir_all(plugins).await?;
        let candidate = temporary_program(plugins)?;
        tokio::fs::copy(path, &candidate).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700)).await?;
        }
        if let Some(hash) = expected {
            checksum::verify(&candidate, hash).await?;
        }
        let info = read_info(&candidate).await?;
        Ok(Self {
            path: candidate,
            info,
        })
    }

    pub async fn same_binary(&self, path: &Path) -> Result<bool> {
        Ok(checksum::hash_file(&self.path).await? == checksum::hash_file(path).await?)
    }
}
