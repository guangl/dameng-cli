use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::catalog::{Catalog, Installed, Source, migrate_id, validate_id};
use crate::config::Config;
use crate::install::{self, Candidate};
use crate::release::{self, TARGET, sha256};

pub fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    format: u32,
    target: String,
    plugins: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacy_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    sha256: String,
    #[serde(flatten)]
    origin: Source,
}

impl Entry {
    fn matches_version(&self, version: &str) -> bool {
        self.version.as_deref().is_none_or(|v| v == version)
    }

    fn validate(&self) -> Result<()> {
        validate_id(&self.id)?;
        if let Some(name) = &self.local_command {
            crate::catalog::validate_local_command(name)?;
        }
        if let Some(legacy) = &self.legacy_id {
            ensure!(
                legacy != &self.id && migrate_id(legacy, &self.origin.source)? == self.id,
                "旧插件 ID 与清单不匹配"
            );
        }
        ensure!(
            self.sha256.len() == 64 && self.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
            "无效的 SHA-256"
        );
        let origin = &self.origin;
        match origin.kind() {
            "github" => {
                let url = origin
                    .source
                    .split_once('@')
                    .map_or(origin.source.as_str(), |(url, _)| url);
                install::github_url(url)?;
            }
            "release" => {
                install::github_url(&origin.source)?;
                ensure!(origin.build.is_none(), "Release 记录含有源码构建选项");
            }
            _ => ensure!(
                Path::new(&origin.source).is_absolute() && origin.build.is_none(),
                "无效的本地文件来源"
            ),
        }
        Ok(())
    }

    async fn online(
        &self,
        config: &Config,
        files: Option<&Path>,
        relative_path: &str,
        same_target: bool,
    ) -> Result<(Candidate, Source)> {
        let origin = &self.origin;
        match origin.kind() {
            "github" => {
                let url = origin
                    .source
                    .split_once('@')
                    .map_or(origin.source.as_str(), |(url, _)| url);
                let build = origin
                    .build
                    .as_ref()
                    .context("旧记录缺少 Git 提交，请用离线包恢复，或在源机器重新安装后再导出")?;
                Ok((
                    install::build_github(&config.plugins, &install::github_url(url)?, build)
                        .await?,
                    origin.clone(),
                ))
            }
            "release" => {
                release::prepare(
                    &config.plugins,
                    &origin.source,
                    origin.release_tag.as_deref(),
                    same_target.then_some(&self.sha256),
                )
                .await
            }
            _ => {
                let path = if let Some(dir) = files {
                    dir.join(relative_path)
                } else {
                    PathBuf::from(&origin.source)
                };
                let path = path.canonicalize().with_context(|| {
                    format!(
                        "缺少本地插件 {}。可在 --files-dir 目录中提供相对路径为 {} 的程序",
                        path.display(),
                        relative_path
                    )
                })?;
                let candidate = Candidate::prepare_checked(
                    &config.plugins,
                    &path,
                    same_target.then_some(&self.sha256),
                )
                .await?;
                Ok((candidate, Source::file(&path)?))
            }
        }
    }
}

pub fn export(config: &Config, destination: &Path, bundle: bool) -> Result<()> {
    ensure!(
        !destination.try_exists()?,
        "目标已存在：{}",
        destination.display()
    );
    let staging = if bundle {
        let stage = tempfile::tempdir_in(parent(destination))?;
        fs::create_dir(stage.path().join("plugins"))?;
        Some(stage)
    } else {
        None
    };
    let mut entries = Vec::new();

    {
        // Hold a shared catalog lock until all referenced executables have been read.
        let db = Catalog::read(&config.data)?;
        for item in db.all_installed()? {
            let installed = config.plugins.join(item.executable);
            let hash = if let Some(stage) = &staging {
                let rel = format!("plugins/{}", item.info.id);
                let dest = stage.path().join(&rel);
                fs::create_dir_all(dest.parent().unwrap())?;
                fs::copy(installed, &dest)?;
                sha256(&dest)?
            } else {
                sha256(&installed)?
            };
            entries.push(Entry {
                id: item.info.id,
                legacy_id: item.legacy_id,
                version: Some(item.info.version),
                local_command: item.info.local_command,
                sha256: hash,
                origin: item.origin,
            });
        }
    }
    let manifest = Manifest::new(TARGET, entries);
    if let Some(stage) = staging {
        let manager = format!("dm{}", std::env::consts::EXE_SUFFIX);
        fs::copy(std::env::current_exe()?, stage.path().join(&manager))?;
        manifest.finish_bundle(&stage, destination, &manager)?;
    } else {
        let manifest = toml::to_string_pretty(&manifest)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent(destination))?;
        tmp.write_all(manifest.as_bytes())?;
        tmp.persist_noclobber(destination)?;
    }
    println!("已导出 {}", destination.display());
    Ok(())
}

impl Manifest {
    fn new(target: &str, plugins: Vec<Entry>) -> Self {
        // Older managers must reject records whose command name or version semantics they cannot preserve.
        let format = if plugins
            .iter()
            .any(|p| p.local_command.is_some() || p.version.is_none())
        {
            3
        } else {
            2
        };
        Self {
            format,
            target: target.into(),
            plugins,
        }
    }

    fn finish_bundle(
        &self,
        stage: &tempfile::TempDir,
        destination: &Path,
        manager: &str,
    ) -> Result<()> {
        let dir = stage.path();
        fs::write(dir.join("manifest.toml"), toml::to_string_pretty(self)?)?;
        let mut sums = String::new();
        for p in &self.plugins {
            sums.push_str(&format!("{}  plugins/{}\n", p.sha256, p.id));
        }
        for name in [manager, "manifest.toml"] {
            sums.push_str(&format!("{}  {name}\n", sha256(&dir.join(name))?));
        }
        fs::write(dir.join("SHA256SUMS"), sums)?;
        fs::rename(dir, destination)?;
        Ok(())
    }
}

pub async fn release_bundle(
    config: &Config,
    destination: &Path,
    target: &str,
    ids: Vec<String>,
    manager: Option<&Path>,
) -> Result<()> {
    ensure!(
        !destination.try_exists()?,
        "目标已存在：{}",
        destination.display()
    );
    ensure!(
        !target.is_empty()
            && target
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
        "无效的目标平台"
    );
    let db = Catalog::read(&config.data)?;
    let installed: BTreeMap<_, _> = db
        .all_installed()?
        .into_iter()
        .map(|p| (p.info.id.clone(), p))
        .collect();
    let selected = if ids.is_empty() {
        installed.keys().cloned().collect::<BTreeSet<_>>()
    } else {
        let mut selected = BTreeSet::new();
        for selector in ids {
            let id = if selector.starts_with('@') {
                crate::catalog::validate_id(&selector)?;
                selector
            } else {
                db.select_installed(&selector)?.info.id
            };
            selected.insert(id);
        }
        selected
    };
    drop(db);
    let stage = tempfile::tempdir_in(parent(destination))?;
    let dir = stage.path();
    fs::create_dir(dir.join("plugins"))?;
    let mut entries = Vec::new();
    for id in selected {
        let installed = installed.get(&id);
        let (repo, tag) = if let Some(item) = installed {
            let tag = item.origin.release_tag.as_deref().with_context(|| {
                format!(
                    "{id} 不是 Release 来源，无法选择目标平台程序。可用 --plugin 指定 Release 插件"
                )
            })?;
            (item.origin.source.as_str(), Some(tag))
        } else {
            (release::repo_for_id(&id)?, None)
        };
        let artifact = release::lookup(repo, tag)
            .await
            .with_context(|| format!("查询 {id}"))?;
        let path = dir.join("plugins").join(&id);
        fs::create_dir_all(parent(&path))?;
        artifact
            .download(repo, target, &path)
            .await
            .with_context(|| format!("下载 {id} 的 {target} 程序"))?;
        let source = install::github_url(repo)?.trim_end_matches(".git").into();
        entries.push(Entry {
            id,
            version: installed.map(|p| p.info.version.clone()),
            local_command: installed.and_then(|p| p.info.local_command.clone()),
            legacy_id: installed.and_then(|p| p.legacy_id.clone()),
            sha256: release::hash_file(&path).await?,
            origin: Source {
                source,
                build: None,
                release_tag: Some(artifact.tag_name),
            },
        });
    }
    let manifest = Manifest::new(target, entries);
    let name = if target.contains("windows") {
        "dm.exe"
    } else {
        "dm"
    };
    let output = dir.join(name);
    if let Some(path) = manager {
        fs::copy(path, &output).with_context(|| format!("复制管理器 {}", path.display()))?;
    } else if target == TARGET {
        fs::copy(std::env::current_exe()?, &output)?;
    } else {
        let repo = "guangl/dm-cli";
        let manager_release = release::lookup(repo, None).await?;
        let version = semver::Version::parse(manager_release.tag_name.trim_start_matches('v'))?;
        let minimum = if manifest.format == 3 {
            semver::Version::new(0, 2, 2)
        } else {
            semver::Version::new(0, 2, 1)
        };
        ensure!(
            version >= minimum,
            "目标平台管理器至少需要 v{minimum}，当前发布版为 {}，可用 --manager 提供目标平台程序",
            manager_release.tag_name
        );
        manager_release
            .download_manager(repo, target, &output)
            .await
            .context("下载目标平台管理器")?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&output, fs::Permissions::from_mode(0o755))?;
    }
    manifest.finish_bundle(&stage, destination, name)?;
    println!("已导出 {}", destination.display());
    Ok(())
}

struct PreparedRestore {
    candidate: Candidate,
    origin: Source,
    previous: Option<Installed>,
    legacy_id: Option<String>,
}

type Rename = (Installed, String);

enum RestoreStep {
    Rename(Vec<Rename>),
    Publish(Box<PreparedRestore>),
}

#[derive(Clone)]
struct RestoreName {
    name: String,
    explicit: bool,
}

impl RestoreName {
    fn for_plugin(info: &crate::catalog::PluginInfo, fallback_alias: Option<&str>) -> Self {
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

fn plan_restore_commands(
    config: &Config,
    mut renames: BTreeMap<String, Rename>,
    items: Vec<PreparedRestore>,
    aliases: &BTreeMap<String, String>,
) -> Result<Vec<RestoreStep>> {
    if items.is_empty() && renames.is_empty() && aliases.is_empty() {
        return Ok(Vec::new());
    }
    let order: Vec<_> = items
        .iter()
        .map(|item| item.candidate.info.id.clone())
        .collect();
    let mut pending: BTreeMap<_, _> = order.iter().cloned().zip(items).collect();
    let mut current = BTreeMap::new();
    for (info, _) in Catalog::read(&config.data)?.list()? {
        current.insert(info.id.clone(), RestoreName::for_plugin(&info, None));
    }
    let mut planned = current.clone();
    for (id, (_, alias)) in &renames {
        planned.insert(
            id.clone(),
            RestoreName {
                name: alias.clone(),
                explicit: true,
            },
        );
    }
    for (id, item) in &pending {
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
    let mut dependencies = BTreeMap::new();
    for id in pending.keys().chain(renames.keys()).chain(aliases.values()) {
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
        let blockers: Vec<_> = current
            .iter()
            .filter(|(other, name)| *other != id && desired.conflicts(name))
            .map(|(other, _)| other.clone())
            .collect();
        dependencies.insert(id.clone(), blockers);
    }

    let mut ready = Vec::new();
    while !pending.is_empty() || !renames.is_empty() {
        // A rename may exchange names with any other rename in the same transaction.
        // Only renames that depend (transitively) on uninstalled binaries must wait.
        let mut blocked = BTreeMap::new();
        loop {
            let before = blocked.len();
            for id in renames.keys() {
                if !blocked.contains_key(id)
                    && let Some(owner) = dependencies[id]
                        .iter()
                        .find(|owner| pending.contains_key(*owner) || blocked.contains_key(*owner))
                {
                    blocked.insert(id.clone(), owner.clone());
                }
            }
            if blocked.len() == before {
                break;
            }
        }
        if blocked.len() < renames.len() {
            let (waiting, batch): (BTreeMap<_, _>, BTreeMap<_, _>) = renames
                .into_iter()
                .partition(|(id, _)| blocked.contains_key(id));
            renames = waiting;
            ready.push(RestoreStep::Rename(batch.into_values().collect()));
            continue;
        }
        let next = order
            .iter()
            .filter(|id| pending.contains_key(*id))
            .find(|id| {
                if let Some(owner) = dependencies[*id]
                    .iter()
                    .find(|owner| pending.contains_key(*owner) || renames.contains_key(*owner))
                {
                    blocked.insert((*id).clone(), owner.clone());
                    false
                } else {
                    true
                }
            });
        if let Some(id) = next {
            ready.push(RestoreStep::Publish(Box::new(pending.remove(id).unwrap())));
            continue;
        }
        // Every remaining step waits for another. Follow the links to an actual cycle.
        let mut id = pending.keys().next().unwrap();
        let mut seen = BTreeSet::new();
        while seen.insert(id) {
            id = &blocked[id];
        }
        let mut cycle = vec![id.as_str()];
        let mut other = &blocked[id];
        while other != id {
            cycle.push(other);
            other = &blocked[other];
        }
        // At least one name in a cycle is explicitly assigned by the manifest: two
        // default names can coexist, and an unchanged alias cannot be vacated.
        let owner = cycle
            .iter()
            .find(|id| aliases.values().any(|owner| owner == **id))
            .context("插件的本地命名已变更，请重试恢复")?;
        let mut temporary = String::from("dm-restore-temp");
        while current
            .values()
            .chain(planned.values())
            .any(|name| name.name == temporary)
        {
            temporary.push('-');
        }
        anyhow::bail!(
            "插件 {} 存在循环命名依赖，请先执行 dm rename {owner} {temporary}，再重试恢复",
            cycle.join("、")
        );
    }
    Ok(ready)
}

fn apply_renames(config: &Config, renames: Vec<Rename>) -> Result<()> {
    let _locks = renames
        .iter()
        .map(|(old, _)| crate::hooks::lock(&config.data, &old.info.id))
        .collect::<Result<Vec<_>>>()?;
    let db = Catalog::open(&config.data)?;
    db.conn.execute_batch("BEGIN TRANSACTION")?;
    for (old, alias) in &renames {
        let changed = db.conn.execute("UPDATE plugins SET local_command=? WHERE id=? AND executable=? AND local_command IS NOT DISTINCT FROM ?", duckdb::params![alias, old.info.id, old.executable, old.info.local_command])?;
        ensure!(changed == 1, "{} 已被其他进程修改，请重试", old.info.id);
    }
    for (old, alias) in renames {
        db.check_local_command(&old.info.id, &alias)?;
    }
    db.conn.execute_batch("COMMIT")?;
    Ok(())
}

pub async fn restore(
    config: &Config,
    path: &Path,
    offline: bool,
    files: Option<&Path>,
    replace: bool,
    home: Option<&Path>,
) -> Result<()> {
    let manifest_path = if offline {
        path.join("manifest.toml")
    } else {
        path.into()
    };
    let manifest: Manifest = toml::from_str(
        &tokio::fs::read_to_string(&manifest_path)
            .await
            .with_context(|| format!("读取清单 {}", manifest_path.display()))?,
    )?;
    ensure!(
        matches!(manifest.format, 1..=3),
        "不支持清单格式 {}",
        manifest.format
    );
    let same_target = manifest.target == TARGET;
    ensure!(
        !offline || same_target,
        "离线包目标为 {}，当前平台为 {TARGET}",
        manifest.target
    );

    log::debug!(
        "恢复清单 plugins={} offline={offline}",
        manifest.plugins.len()
    );
    let mut ids = BTreeSet::new();
    let mut aliases = BTreeMap::new();
    let mut entries = Vec::new();
    for mut entry in manifest.plugins {
        let relative_path = entry.id.clone();
        if manifest.format == 1 {
            entry.id = migrate_id(&entry.id, &entry.origin.source)?;
            entry.legacy_id = (relative_path != entry.id).then(|| relative_path.clone());
        }
        entry.validate()?;
        ensure!(
            entry.version.is_some() || (manifest.format == 3 && entry.origin.kind() == "release"),
            "清单缺少插件版本"
        );
        if let Some(alias) = &entry.local_command {
            ensure!(
                aliases.insert(alias.clone(), entry.id.clone()).is_none(),
                "清单中命令名 {alias} 重复"
            );
        }
        ensure!(ids.insert(entry.id.clone()), "清单中插件 {} 重复", entry.id);
        entries.push((entry, relative_path));
    }
    let mut pending = Vec::new();
    let mut renames = BTreeMap::new();
    for (entry, relative_path) in &entries {
        let origin = &entry.origin;
        let previous = Catalog::lookup(&config.data, &entry.id).await?;
        let rename = previous
            .as_ref()
            .zip(entry.local_command.as_ref())
            .filter(|(old, name)| old.info.local_command.as_ref() != Some(name));
        ensure!(
            rename.is_none() || replace,
            "{} 的本地命令名与清单不同，需要 --replace",
            entry.id
        );
        let existing_matches = if let Some(old) = &previous {
            let binary = config.plugins.join(&old.executable);
            let origin_matches =
                &old.origin == origin && (offline || origin.kind() != "file" || files.is_none());
            origin_matches
                && entry.matches_version(&old.info.version)
                && binary.is_file()
                && (!same_target
                    || (!offline && origin.kind() == "github" && origin.build.is_some())
                    || release::hash_file(&binary)
                        .await?
                        .eq_ignore_ascii_case(&entry.sha256))
        } else {
            false
        };
        if existing_matches {
            if offline {
                release::verify(&path.join("plugins").join(relative_path), &entry.sha256).await?;
            }
            if let Some((old, name)) = rename {
                renames.insert(entry.id.clone(), (old.clone(), name.clone()));
            }
            println!("{} 已安装", entry.id);
            continue;
        }

        let (mut candidate, actual_origin) = if offline {
            let binary = path.join("plugins").join(relative_path);
            (
                Candidate::prepare_checked(&config.plugins, &binary, Some(&entry.sha256)).await?,
                origin.clone(),
            )
        } else {
            entry
                .online(config, files, relative_path, same_target)
                .await?
        };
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
                if let Some((old, name)) = rename {
                    renames.insert(entry.id.clone(), (old.clone(), name.clone()));
                }
                println!("{} 已安装", entry.id);
                continue;
            }
            ensure!(replace, "{} 已安装且与清单不同，需要 --replace", entry.id);
        }
        candidate
            .info
            .local_command
            .clone_from(&entry.local_command);
        pending.push(PreparedRestore {
            candidate,
            origin: actual_origin,
            previous,
            legacy_id,
        });
    }
    let steps = plan_restore_commands(config, renames, pending, &aliases)?;
    let mut examples = Vec::new();
    for step in steps {
        let item = match step {
            RestoreStep::Rename(renames) => {
                apply_renames(config, renames)?;
                continue;
            }
            RestoreStep::Publish(item) => item,
        };
        let mode = install::Publish::Restore(item.previous, item.legacy_id);
        let info = item.candidate.publish(config, item.origin, mode).await?;
        println!("已恢复 {}", info.id);
        examples.push(info);
    }
    for info in examples {
        install::print_example(config, &info, home);
    }
    Ok(())
}
