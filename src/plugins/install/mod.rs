mod candidate;
mod publish;

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

use crate::catalog::Catalog;
use crate::plugins::hooks::{self, Hook};
use crate::runtime::blocking;
use crate::runtime::config::Config;
use crate::runtime::diagnostics::outln;
use candidate::temporary_program;

pub use candidate::{Candidate, require_program, source_info};
pub use publish::{Publish, commit_batch};

fn executable_name(path: &Path) -> Result<String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .context("无法读取暂存插件的程序文件名")
}

pub fn rollback(config: &Config, selector: &str) -> Result<()> {
    let db = Catalog::open(&config.data)?;
    let current = db.select_installed(selector)?;
    let id = &current.info.id;
    let _lock = hooks::lock(&config.data, id)?;
    let tx = db.conn.unchecked_transaction()?;
    let mut previous = crate::catalog::take_previous(&tx, id)?
        .with_context(|| format!("{id} 没有可回退的上一版程序"))?;
    previous.info.local_command = current.info.local_command;
    db.check_command(&previous.info)?;
    let path = config.plugins.join(&previous.executable);
    require_program(
        &path,
        format_args!("找不到 {id} 的上一版程序 {}", path.display()),
    )?;
    // Concurrent probes identify an installation by its executable name. Reactivating
    // the old name would let work started before the upgrade overwrite this rollback.
    let restored = temporary_program(&config.plugins)?;
    fs::copy(&path, &restored)?;
    previous.executable = executable_name(&restored)?;
    previous.index = None;
    previous.write(&tx)?;
    let restored = restored.keep()?;
    if let Err(err) = tx.commit() {
        discard(restored);
        return Err(err.into());
    }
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

fn discard(path: PathBuf) {
    if let Err(e) = fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        crate::runtime::diagnostics::warn(
            anyhow::Error::from(e).context(format!("旧程序 {} 清理失败", path.display())),
        );
    }
}
