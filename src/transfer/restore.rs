use std::path::Path;

use anyhow::{Result, ensure};

use super::RestoreInput;
use super::manifest::{Entry, RestoreManifest};
use crate::catalog::{Catalog, Installed};
use crate::plugins::discovery;
use crate::plugins::install::InstallBatch;
use crate::runtime::config::Config;
use crate::runtime::diagnostics::outln;
use crate::runtime::{blocking, checksum};

struct RestorePlan<'a> {
    config: &'a Config,
    input: RestoreInput<'a>,
    same_target: bool,
    replace: bool,
    batch: InstallBatch,
    restored: Vec<String>,
    kept: Vec<String>,
}

impl RestorePlan<'_> {
    async fn add(
        &mut self,
        entry: Entry,
        relative_path: &str,
        previous: Option<Installed>,
    ) -> Result<()> {
        let rename = previous.as_ref().and_then(|old| {
            entry
                .local_command
                .as_ref()
                .filter(|name| old.info.local_command.as_ref() != Some(*name))
        });
        ensure!(
            rename.is_none() || self.replace,
            "{} 的本地命令名与清单不同，需要 --replace",
            entry.id
        );
        let previous = match previous {
            Some(old)
                if self
                    .input
                    .matches_installed(self.config, &entry, &old, self.same_target)
                    .await? =>
            {
                if let RestoreInput::Bundle(bundle) = self.input {
                    checksum::verify(&bundle.join("plugins").join(relative_path), &entry.sha256)
                        .await?;
                }
                self.kept.push(entry.id);
                self.batch.retain(old, rename.cloned());
                return Ok(());
            }
            other => other,
        };

        let (mut candidate, origin) = self
            .input
            .prepare(self.config, &entry, relative_path, self.same_target)
            .await?;
        let legacy_id = candidate.scope_id(&entry.id, entry.legacy_id.as_deref());
        ensure!(
            candidate.info.id == entry.id && entry.matches_version(&candidate.info.version),
            "插件元数据与清单不匹配：预期 {}，版本 {}，实际 {} {}",
            entry.id,
            entry.version.as_deref().unwrap_or("由程序声明"),
            candidate.info.id,
            candidate.info.version
        );
        let previous = if let Some(old) = previous {
            let installed = self.config.plugins.join(&old.executable);
            if old.origin == origin
                && entry.matches_version(&old.info.version)
                && installed.is_file()
                && candidate.same_binary(&installed).await?
            {
                self.kept.push(entry.id);
                self.batch.retain(old, rename.cloned());
                return Ok(());
            }
            ensure!(
                self.replace,
                "{} 已安装且与清单不同，需要 --replace",
                entry.id
            );
            Some(old)
        } else {
            None
        };
        candidate.info.local_command = entry.local_command;
        let item = candidate
            .stage(self.config, origin, previous, legacy_id)
            .await?;
        self.batch.push(item);
        self.restored.push(entry.id);
        Ok(())
    }
}

pub async fn restore(
    config: &Config,
    input: RestoreInput<'_>,
    replace: bool,
    home: Option<&Path>,
) -> Result<()> {
    let manifest = RestoreManifest::read(&input).await?;
    if manifest.entries.is_empty() {
        return Ok(());
    }
    let ids = manifest.entries.iter().map(|(e, _)| e.id.clone()).collect();
    let data = config.data.clone();
    let mut installed = blocking(move || Catalog::read(&data)?.installed_by_ids(ids)).await?;
    let mut plan = RestorePlan {
        config,
        input,
        same_target: manifest.same_target,
        replace,
        batch: InstallBatch::default(),
        restored: Vec::new(),
        kept: Vec::new(),
    };
    for (entry, relative_path) in manifest.entries {
        let previous = installed.remove(&entry.id);
        plan.add(entry, &relative_path, previous).await?;
    }
    plan.batch.commit(config).await?;
    for id in plan.kept {
        outln!("{id} 已安装")?;
    }
    discovery::print_installed(config, &plan.restored, home, "已恢复")
}
