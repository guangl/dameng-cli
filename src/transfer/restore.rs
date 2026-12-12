use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, ensure};

use super::RestoreInput;
use super::manifest::{Entry, RestoreManifest};
use crate::catalog::{Catalog, Installed, PluginInfo, Source};
use crate::plugins::install::{self, Candidate};
use crate::plugins::{discovery, hooks};
use crate::runtime::config::Config;
use crate::runtime::diagnostics::outln;
use crate::runtime::{blocking, checksum};

struct PreparedRestore {
    candidate: Candidate,
    origin: Source,
    previous: Option<Installed>,
    legacy_id: Option<String>,
}

type Rename = (Installed, String);

struct RestoreName {
    name: String,
    explicit: bool,
}

impl RestoreName {
    fn for_plugin(info: &PluginInfo, fallback_alias: Option<&str>) -> Self {
        let alias = info.local_command.as_deref().or(fallback_alias);
        Self {
            name: alias.unwrap_or_else(|| info.command_name()).into(),
            explicit: alias.is_some(),
        }
    }

    fn conflicts(&self, other: &Self) -> bool {
        self.name == other.name && (self.explicit || other.explicit)
    }
}

#[derive(Default)]
struct RestorePlan {
    pending: Vec<PreparedRestore>,
    renames: BTreeMap<String, Rename>,
    unchanged: BTreeMap<String, String>,
}

impl RestorePlan {
    fn keep_installed(
        &mut self,
        _config: &Config,
        old: &Installed,
        rename: Option<&String>,
    ) -> Result<()> {
        let id = &old.info.id;
        #[cfg(unix)]
        {
            use std::ffi::CString;
            use std::os::unix::ffi::OsStrExt;
            let path = _config.plugins.join(&old.executable);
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
        if let Some(name) = rename {
            self.renames
                .insert(id.to_owned(), (old.clone(), name.clone()));
        } else {
            self.unchanged.insert(id.clone(), old.executable.clone());
        }
        outln!("{id} 已安装")
    }

    async fn add(
        &mut self,
        config: &Config,
        input: &RestoreInput<'_>,
        (entry, relative_path): (Entry, String),
        previous: Option<Installed>,
        same_target: bool,
        replace: bool,
    ) -> Result<()> {
        let rename = previous.as_ref().and_then(|old| {
            entry
                .local_command
                .as_ref()
                .filter(|name| old.info.local_command.as_ref() != Some(*name))
        });
        ensure!(
            rename.is_none() || replace,
            "{} 的本地命令名与清单不同，需要 --replace",
            entry.id
        );
        if let Some(old) = &previous
            && input
                .matches_installed(config, &entry, old, same_target)
                .await?
        {
            if let RestoreInput::Bundle(bundle) = input {
                checksum::verify(&bundle.join("plugins").join(relative_path), &entry.sha256)
                    .await?;
            }
            return self.keep_installed(config, old, rename);
        }

        let (mut candidate, actual_origin) = input
            .prepare(config, &entry, &relative_path, same_target)
            .await?;
        let legacy_id = if entry.legacy_id.as_ref() == Some(&candidate.info.id) {
            Some(std::mem::replace(&mut candidate.info.id, entry.id.clone()))
        } else {
            None
        };
        ensure!(
            candidate.info.id == entry.id && entry.matches_version(&candidate.info.version),
            "插件元数据与清单不匹配：预期 {}，版本 {}，实际 {} {}",
            entry.id,
            entry.version.as_deref().unwrap_or("由程序声明"),
            candidate.info.id,
            candidate.info.version
        );
        if let Some(old) = &previous {
            let installed = config.plugins.join(&old.executable);
            if old.origin == actual_origin
                && entry.matches_version(&old.info.version)
                && installed.is_file()
                && candidate.same_binary(&installed).await?
            {
                return self.keep_installed(config, old, rename);
            }
            ensure!(replace, "{} 已安装且与清单不同，需要 --replace", entry.id);
        }
        candidate.info.local_command = entry.local_command;
        self.pending.push(PreparedRestore {
            candidate,
            origin: actual_origin,
            previous,
            legacy_id,
        });
        Ok(())
    }

    async fn recheck_unchanged(&self, config: &Config) -> Result<()> {
        if self.unchanged.is_empty() {
            return Ok(());
        }
        let current = snapshot(config, self.unchanged.keys().cloned().collect()).await?;
        for (id, executable) in &self.unchanged {
            ensure!(
                current.get(id).is_some_and(|p| p.executable == *executable),
                "{id} 已被其他进程修改，请重新检查"
            );
        }
        Ok(())
    }

    fn validate_commands(&self, config: &Config, aliases: &BTreeMap<String, String>) -> Result<()> {
        if self.pending.is_empty() && self.renames.is_empty() && aliases.is_empty() {
            return Ok(());
        }
        let mut planned = BTreeMap::new();
        for (info, _) in Catalog::read(&config.data)?.list()? {
            planned.insert(info.id.clone(), RestoreName::for_plugin(&info, None));
        }
        for (id, (_, alias)) in &self.renames {
            planned.insert(
                id.clone(),
                RestoreName {
                    name: alias.clone(),
                    explicit: true,
                },
            );
        }
        for item in &self.pending {
            let id = &item.candidate.info.id;
            let old_alias = item
                .previous
                .as_ref()
                .and_then(|old| old.info.local_command.as_deref());
            planned.insert(
                id.clone(),
                RestoreName::for_plugin(&item.candidate.info, old_alias),
            );
        }

        for (alias, id) in aliases {
            ensure!(
                planned
                    .get(id)
                    .is_some_and(|n| n.explicit && n.name == *alias),
                "{id} 的本地命令名在准备恢复时已变更，请重试"
            );
        }
        for id in self
            .pending
            .iter()
            .map(|i| &i.candidate.info.id)
            .chain(self.renames.keys())
            .chain(aliases.values())
        {
            let desired = planned
                .get(id)
                .with_context(|| format!("{id} 已被其他进程移除，请重试"))?;
            if let Some((owner, _)) = planned
                .iter()
                .find(|(other, name)| *other != id && desired.conflicts(name))
            {
                anyhow::bail!(
                    "命令名 {} 同时分配给 {id} 和 {owner}，请先用 dm rename 调整命名",
                    desired.name
                );
            }
        }
        Ok(())
    }

    async fn apply(
        self,
        config: &Config,
        aliases: &BTreeMap<String, String>,
        home: Option<&Path>,
    ) -> Result<()> {
        self.validate_commands(config, aliases)?;
        let mut installs = Vec::new();
        let mut examples = Vec::new();
        for item in self.pending {
            let mode = install::Publish::Restore(item.previous, item.legacy_id);
            examples.push(item.candidate.info.clone());
            installs.push(item.candidate.stage(config, item.origin, mode).await?);
        }
        install::commit_batch(config, self.renames.into_values().collect(), installs).await?;
        for info in examples {
            outln!("已恢复 {}", info.id)?;
            discovery::print_example(config, &info, home)?;
        }
        Ok(())
    }
}

async fn snapshot(config: &Config, ids: Vec<String>) -> Result<BTreeMap<String, Installed>> {
    let data = config.data.clone();
    blocking(move || Catalog::read(&data)?.installed_by_ids(ids)).await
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
    let batched = manifest.entries.len() > 1;
    let ids = manifest.entries.iter().map(|(e, _)| e.id.clone()).collect();
    let mut installed = snapshot(config, ids).await?;
    let mut plan = RestorePlan::default();
    for record in manifest.entries {
        let previous = installed.remove(&record.0.id);
        plan.add(
            config,
            &input,
            record,
            previous,
            manifest.same_target,
            replace,
        )
        .await?;
    }
    // Stage and rename lock changed entries. Protect retained entries too, from
    // the final snapshot through the hooks, without holding a catalog lock.
    let mut retained_locks = Vec::new();
    if batched {
        for id in plan.unchanged.keys() {
            retained_locks.push(hooks::lock(&config.data, id)?);
        }
        plan.recheck_unchanged(config).await?;
    }
    plan.apply(config, &manifest.aliases, home).await
}
