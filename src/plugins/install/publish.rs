use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use tempfile::TempPath;

use super::{Candidate, discard, executable_name};
use crate::catalog::{Catalog, Installed, PluginInfo, Source, validate_id};
use crate::plugins::hooks::{self, Hook};
use crate::runtime::blocking;
use crate::runtime::config::Config;

pub enum Publish {
    Install { replace: bool },
    Upgrade(Installed),
    Restore(Option<Installed>, Option<String>),
}

impl Publish {
    fn check_current(&self, id: &str, current: Option<&Installed>) -> Result<()> {
        let (replace, previous) = match self {
            Publish::Install { replace } => (*replace, None),
            Publish::Upgrade(old) => (true, Some(old)),
            Publish::Restore(old, _) => (old.is_some(), old.as_ref()),
        };
        if let Some(previous) = previous {
            ensure!(id == previous.info.id, "来源插件 ID 已变化");
            ensure!(
                current.is_some_and(|p| p.executable == previous.executable
                    && (!matches!(self, Publish::Restore(..))
                        || p.info.local_command == previous.info.local_command)),
                "{id} 已被其他进程修改，请重新检查"
            );
        }
        ensure!(
            replace || current.is_none(),
            "{id} 已安装，更新请使用 --replace"
        );
        Ok(())
    }
}

enum CommandCheck {
    Restore,
    ExplicitAlias,
    None,
}

impl Candidate {
    pub async fn publish(
        self,
        config: &Config,
        origin: Source,
        mode: Publish,
    ) -> Result<PluginInfo> {
        let outcome = self.stage(config, origin, mode).await?;
        let info = outcome.installed.info.clone();
        commit_batch(config, Vec::new(), vec![outcome]).await?;
        Ok(info)
    }

    pub async fn stage(
        mut self,
        config: &Config,
        origin: Source,
        mode: Publish,
    ) -> Result<StagedInstall> {
        let legacy_id = match &mode {
            Publish::Upgrade(previous) if previous.legacy_id.as_ref() == Some(&self.info.id) => {
                Some(std::mem::replace(
                    &mut self.info.id,
                    previous.info.id.clone(),
                ))
            }
            Publish::Restore(_, legacy) => legacy.clone(),
            _ => None,
        };
        validate_id(&self.info.id)?;
        let id = &self.info.id;
        let lock = hooks::lock(&config.data, id)?;
        let old = Catalog::lookup(&config.data, id).await?;
        mode.check_current(id, old.as_ref())?;

        let command_check = match (&mode, &self.info.local_command) {
            (Publish::Restore(..), _) => CommandCheck::Restore,
            (_, Some(alias)) => {
                Catalog::read(&config.data)?.check_local_command(id, alias)?;
                CommandCheck::ExplicitAlias
            }
            (_, None) => CommandCheck::None,
        };
        if self.info.local_command.is_none()
            && let Some(previous) = &old
        {
            self.info
                .local_command
                .clone_from(&previous.info.local_command);
        }
        let save_current = if let Some(old) = &old {
            let active = config.plugins.join(&old.executable);
            active.is_file()
                && (old.origin != origin
                    || old.info.version != self.info.version
                    || !self.same_binary(&active).await?)
        } else {
            false
        };
        let keep_index = matches!(mode, Publish::Upgrade(_));
        let installed = Installed {
            legacy_id,
            legacy_data_dir: old.as_ref().is_some_and(|p| p.legacy_data_dir),
            info: self.info,
            origin,
            index: None,
            executable: executable_name(&self.path)?,
        };
        Ok(StagedInstall {
            path: self.path,
            installed,
            old,
            command_check,
            save_current,
            obsolete: None,
            keep_index,
            _lock: lock,
        })
    }
}

pub struct StagedInstall {
    path: TempPath,
    installed: Installed,
    old: Option<Installed>,
    command_check: CommandCheck,
    save_current: bool,
    obsolete: Option<String>,
    keep_index: bool,
    _lock: fs::File,
}

impl StagedInstall {
    async fn hook(&self, config: &Config, install: Hook, upgrade: Hook) -> Result<()> {
        let info = &self.installed.info;
        let (hook, previous, data_id) = match &self.old {
            Some(old) => (upgrade, Some(old.info.version.as_str()), old.data_id()),
            None => (install, None, info.id.as_str()),
        };
        hooks::run(config, &self.path, info, hook, previous, data_id).await
    }
}

fn write_batch(
    data: &Path,
    renames: &[(Installed, String)],
    mut installs: Vec<StagedInstall>,
) -> Result<Vec<StagedInstall>> {
    let db = Catalog::open(data)?;
    let tx = db.conn.unchecked_transaction()?;
    for (old, alias) in renames {
        db.rename_if_current(old, alias)?;
    }
    for item in &mut installs {
        let plugin = &mut item.installed;
        if item.keep_index {
            plugin.index = db.installed(&plugin.info.id)?.and_then(|p| p.index);
        }
        item.obsolete = db.write_install(plugin, item.save_current)?;
    }
    // All lookups now see the final command owners, including replaced binaries.
    for (old, alias) in renames {
        db.check_local_command(&old.info.id, alias)?;
    }
    for item in &installs {
        let info = &item.installed.info;
        match item.command_check {
            CommandCheck::Restore => db.check_restore_command(info)?,
            CommandCheck::ExplicitAlias => db.check_local_command(&info.id, info.command_name())?,
            CommandCheck::None => {}
        }
    }
    tx.commit()?;
    for item in &mut installs {
        item.path.disable_cleanup(true);
    }
    Ok(installs)
}

pub async fn commit_batch(
    config: &Config,
    renames: Vec<(Installed, String)>,
    installs: Vec<StagedInstall>,
) -> Result<()> {
    if renames.is_empty() && installs.is_empty() {
        return Ok(());
    }
    let _locks = renames
        .iter()
        .map(|(old, _)| hooks::lock(&config.data, &old.info.id))
        .collect::<Result<Vec<_>>>()?;
    for item in &installs {
        item.hook(config, Hook::PreInstall, Hook::PreUpgrade)
            .await?;
    }

    let data = config.data.clone();
    let installs = blocking(move || write_batch(&data, &renames, installs)).await?;

    for item in &installs {
        if let Some(path) = &item.obsolete {
            discard(config.plugins.join(path));
        }
        if let Some(old) = item.old.as_ref().filter(|_| !item.save_current) {
            discard(config.plugins.join(&old.executable));
        }
        let plugin = &item.installed;
        log::info!(
            "已安装 {} version={} source={}",
            plugin.info.id,
            plugin.info.version,
            plugin.origin.kind()
        );
    }
    let mut result = Ok(());
    for item in installs {
        let info = &item.installed.info;
        let post_hook = item
            .hook(config, Hook::PostInstall, Hook::PostUpgrade)
            .await
            .with_context(|| {
                let message = format!("{} {} 已安装，后置钩子未完成", info.id, info.version);
                if item.save_current {
                    format!("{message}。可用 dm rollback {} 恢复上一版程序", info.id)
                } else {
                    message
                }
            });
        // All installs are active, so run every post hook and report the first failure.
        result = result.and(post_hook);
    }
    result
}
