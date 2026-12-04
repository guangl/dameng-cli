use std::fs::{self, File};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::catalog::{PluginInfo, validate_id};
use crate::runtime::config::Config;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Hook {
    PreInstall,
    PostInstall,
    PreUpgrade,
    PostUpgrade,
    PreRemove,
    PostRemove,
}

// Serialize mutations of this ID while allowing hooks to query the catalog.
// Keep lock files across runs so every contender locks the same inode.
pub fn lock(data: &Path, id: &str) -> Result<File> {
    validate_id(id)?;
    let path = data.join("lifecycle-locks").join(id);
    fs::create_dir_all(path.parent().unwrap())?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    lock.try_lock()
        .map_err(std::io::Error::from)
        .with_context(|| {
            format!("无法锁定插件 {id}，请在其他安装、升级、回退或移除操作结束后重试")
        })?;
    Ok(lock)
}

pub async fn run(
    config: &Config,
    path: &Path,
    info: &PluginInfo,
    hook: Hook,
    previous: Option<&str>,
    data_id: &str,
) -> Result<()> {
    if !info.capabilities.hooks.contains(&hook) {
        return Ok(());
    }
    let name = match hook {
        Hook::PreInstall => "pre_install",
        Hook::PostInstall => "post_install",
        Hook::PreUpgrade => "pre_upgrade",
        Hook::PostUpgrade => "post_upgrade",
        Hook::PreRemove => "pre_remove",
        Hook::PostRemove => "post_remove",
    };
    let id = &info.id;
    log::info!("{id} 执行 {name}");
    let mut cmd = Command::new(path);
    cmd.kill_on_drop(true)
        .args(["--dameng-plugin-hook", name])
        .stdin(Stdio::null())
        .env("DM_PLUGIN_ID", id)
        .env("DM_PLUGIN_VERSION", &info.version)
        .env("DM_PLUGIN_DATA_DIR", config.data.join(data_id))
        .env_remove("DM_PLUGIN_PREVIOUS_VERSION");
    if let Some(home) = &config.legacy_home {
        cmd.env("DAMENG_CLI_HOME", home);
    }
    if let Some(version) = previous {
        cmd.env("DM_PLUGIN_PREVIOUS_VERSION", version);
    }
    let mut child = cmd
        .spawn()
        .with_context(|| format!("无法运行 {id} 的 {name}"))?;
    let status = match tokio::time::timeout(Duration::from_secs(60), child.wait()).await {
        Ok(status) => status?,
        Err(_) => {
            child.kill().await?;
            anyhow::bail!("{id} 的 {name} 超时（60 秒）");
        }
    };
    ensure!(status.success(), "{id} 的 {name} 失败（{status}）");
    Ok(())
}
