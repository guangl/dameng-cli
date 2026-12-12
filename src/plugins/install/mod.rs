mod batch;
mod candidate;
mod program;
mod publish;

use std::fs;

use anyhow::{Context, Result, ensure};

use crate::catalog::{Catalog, Change};
use crate::plugins::hooks::{self, Hook};
use crate::runtime::blocking;
use crate::runtime::config::Config;
use crate::runtime::diagnostics::outln;
use program::{discard, executable_name, require_executable, temporary_program};

pub use batch::InstallBatch;
pub use candidate::{Candidate, source_info};
pub use program::require_program;
pub use publish::Publish;

pub fn rename(config: &Config, selector: &str, name: Option<String>) -> Result<String> {
    let db = Catalog::open(&config.data)?;
    let old = db.select_installed(selector)?;
    let id = &old.info.id;
    let _lock = hooks::lock(&config.data, id)?;
    let mut info = old.info.clone();
    info.local_command = name;
    db.check_changes([Change::install(&info, Some(&old))])?;
    db.set_alias(id, info.local_command.as_deref())?;
    Ok(info.command_name().to_owned())
}

pub fn rollback(config: &Config, selector: &str) -> Result<()> {
    let mut db = Catalog::open(&config.data)?;
    let current = db.select_installed(selector)?;
    let id = &current.info.id;
    let _lock = hooks::lock(&config.data, id)?;
    let mut previous = db
        .previous(id)?
        .with_context(|| format!("{id} 没有可回退的上一版程序"))?;
    let path = config.plugins.join(&previous.executable);
    require_executable(&path, id).with_context(|| format!("无法使用 {id} 的上一版程序"))?;
    // Concurrent probes identify an installation by its executable name. Reactivating
    // the old name would let work started before the upgrade overwrite this rollback.
    let mut restored = temporary_program(&config.plugins)?;
    fs::copy(&path, &restored)?;
    previous.executable = executable_name(&restored)?;
    previous
        .info
        .local_command
        .clone_from(&current.info.local_command);
    previous.index = None;
    require_executable(&restored, id)?;
    db.check_changes([Change::install(&previous.info, Some(&current))])?;
    db.restore_previous(&previous)?;
    restored.disable_cleanup(true);
    discard(path);
    discard(config.plugins.join(current.executable));
    outln!(
        "已回退 {id} {} → {}",
        current.info.version,
        previous.info.version
    )?;
    Ok(())
}

pub async fn remove(config: &Config, selector: &str) -> Result<String> {
    let id = Catalog::read(&config.data)?
        .select_installed(selector)?
        .info
        .id;
    let _lock = hooks::lock(&config.data, &id)?;
    let old = Catalog::read(&config.data)?.select_installed(selector)?;
    ensure!(old.info.id == id, "插件执行名已变更，请重试");
    let path = config.plugins.join(&old.executable);
    let data_id = old.data_id();
    hooks::run(config, &path, &old.info, Hook::PreRemove, None, data_id).await?;
    let data = config.data.clone();
    let key = id.to_owned();
    let previous = blocking(move || Catalog::open(&data)?.uninstall(&key)).await?;
    if let Some(executable) = previous {
        discard(config.plugins.join(executable));
    }
    let result = hooks::run(config, &path, &old.info, Hook::PostRemove, None, data_id).await;
    discard(path);
    result.with_context(|| format!("{id} 已移除，后置钩子未完成"))?;
    Ok(id)
}
