use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result};

use crate::catalog::{Catalog, validate_id};
use crate::config::Config;

pub fn run(
    config: &Config,
    name: &str,
    args: &[OsString],
    shorthand: bool,
    home: Option<&Path>,
) -> Result<()> {
    validate_id(name)?;
    // Hold the shared lock through launch so a concurrent upgrade cannot unlink the executable.
    let db = Catalog::read(&config.data)?;
    let plugin = match db.installed(name)? {
        Some(exact) => Some(exact),
        None if shorthand && !name.starts_with("dm-") => db.installed(&format!("dm-{name}"))?,
        None => None,
    }
    .with_context(|| format!("找不到插件 {name}，可用 dm list 查看已安装插件"))?;
    let mut cmd = Command::new(config.plugins.join(plugin.executable));
    cmd.args(args);
    if let Some(home) = home {
        cmd.env("DAMENG_CLI_HOME", home);
    }
    log::debug!("运行插件 {}", plugin.info.id);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(cmd.exec()).with_context(|| format!("无法运行插件 {}", plugin.info.id))
    }
    #[cfg(not(unix))]
    {
        let mut child = cmd
            .spawn()
            .with_context(|| format!("无法运行插件 {}", plugin.info.id))?;
        drop(db);
        std::process::exit(child.wait()?.code().unwrap_or(1))
    }
}
