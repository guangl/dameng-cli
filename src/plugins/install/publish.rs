use anyhow::{Context, Result, ensure};
use tempfile::TempPath;

use super::Candidate;
use super::program::{discard, executable_name};
use crate::catalog::{Catalog, Installed, Source, validate_id};
use crate::plugins::hooks::{self, Hook};
use crate::runtime::config::Config;

pub enum Publish<'a> {
    Install { replace: bool },
    Upgrade(&'a Installed),
}

impl Candidate {
    // A legacy binary may still report its bare ID. Stop accepting that ID
    // once the binary itself declares the scoped name.
    pub fn scope_id(&mut self, id: &str, legacy: Option<&str>) -> Option<String> {
        (legacy == Some(self.info.id.as_str()))
            .then(|| std::mem::replace(&mut self.info.id, id.to_owned()))
    }

    pub async fn publish(
        mut self,
        config: &Config,
        origin: Source,
        mode: Publish<'_>,
    ) -> Result<String> {
        let legacy_id = match mode {
            Publish::Install { .. } => None,
            Publish::Upgrade(old) => {
                let legacy = self.scope_id(&old.info.id, old.legacy_id.as_deref());
                ensure!(self.info.id == old.info.id, "来源插件 ID 已变化");
                legacy
            }
        };
        let id = &self.info.id;
        validate_id(id)?;
        let old = Catalog::lookup(&config.data, id).await?;
        match mode {
            Publish::Install { replace } => {
                ensure!(
                    replace || old.is_none(),
                    "{id} 已安装，更新请使用 --replace"
                );
            }
            Publish::Upgrade(expected) => ensure!(
                old.as_ref()
                    .is_some_and(|p| p.executable == expected.executable),
                "{id} 已被其他进程修改，请重新检查"
            ),
        }
        let mut item = self.stage(config, origin, old, legacy_id).await?;
        item.keep_index = matches!(mode, Publish::Upgrade(_));
        let id = item.installed.info.id.clone();
        let mut batch = super::InstallBatch::default();
        batch.push(item);
        batch.commit(config).await?;
        Ok(id)
    }

    pub async fn stage(
        mut self,
        config: &Config,
        origin: Source,
        old: Option<Installed>,
        legacy_id: Option<String>,
    ) -> Result<StagedInstall> {
        let mut save_current = false;
        if let Some(old) = &old {
            if self.info.local_command.is_none() {
                self.info.local_command.clone_from(&old.info.local_command);
            }
            let active = config.plugins.join(&old.executable);
            save_current = active.is_file()
                && (old.origin != origin
                    || old.info.version != self.info.version
                    || !self.same_binary(&active).await?);
        }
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
            save_current,
            obsolete: None,
            keep_index: false,
        })
    }
}

pub struct StagedInstall {
    pub(super) path: TempPath,
    pub(super) installed: Installed,
    pub(super) old: Option<Installed>,
    save_current: bool,
    obsolete: Option<String>,
    keep_index: bool,
}

impl StagedInstall {
    pub(super) fn has_pre_hook(&self) -> bool {
        self.installed
            .info
            .capabilities
            .hooks
            .contains(&self.pre_hook())
    }

    pub(super) fn pre_hook(&self) -> Hook {
        if self.old.is_some() {
            Hook::PreUpgrade
        } else {
            Hook::PreInstall
        }
    }

    pub(super) async fn hook(&self, config: &Config, hook: Hook) -> Result<()> {
        let info = &self.installed.info;
        let (previous, data_id) = match &self.old {
            Some(old) => (Some(old.info.version.as_str()), old.data_id()),
            None => (None, info.id.as_str()),
        };
        hooks::run(config, &self.path, info, hook, previous, data_id).await
    }

    pub(super) fn write(&mut self, db: &Catalog) -> Result<()> {
        let plugin = &mut self.installed;
        if self.keep_index {
            plugin.index = db.installed(&plugin.info.id)?.and_then(|p| p.index);
        }
        self.obsolete = db.write_install(plugin, self.save_current)?;
        Ok(())
    }

    pub(super) fn activate(&mut self, config: &Config) {
        self.path.disable_cleanup(true);
        if let Some(path) = &self.obsolete {
            discard(config.plugins.join(path));
        }
        if let Some(old) = self.old.as_ref().filter(|_| !self.save_current) {
            discard(config.plugins.join(&old.executable));
        }
        let plugin = &self.installed;
        log::info!(
            "已安装 {} version={} source={}",
            plugin.info.id,
            plugin.info.version,
            plugin.origin.kind()
        );
    }

    pub(super) async fn post_hook(&self, config: &Config) -> Result<()> {
        let info = &self.installed.info;
        let hook = if self.old.is_some() {
            Hook::PostUpgrade
        } else {
            Hook::PostInstall
        };
        self.hook(config, hook).await.with_context(|| {
            let message = format!("{} {} 已安装，后置钩子未完成", info.id, info.version);
            if self.save_current {
                format!("{message}。可用 dm rollback {} 恢复上一版程序", info.id)
            } else {
                message
            }
        })
    }
}
