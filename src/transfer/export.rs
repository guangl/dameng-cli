use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use tempfile::TempDir;

use super::manifest::{Entry, Manifest};
use super::parent;
use crate::catalog::{Catalog, Installed, validate_id};
use crate::plugins::discovery;
use crate::runtime::checksum::{hash_file, sha256};
use crate::runtime::config::Config;
use crate::runtime::diagnostics::outln;
use crate::sources::release::{self, TARGET};

fn check_destination(destination: &Path) -> Result<()> {
    ensure!(
        !destination.try_exists()?,
        "目标已存在：{}",
        destination.display()
    );
    Ok(())
}

fn stage_bundle(destination: &Path) -> Result<TempDir> {
    let stage = tempfile::tempdir_in(parent(destination))?;
    fs::create_dir(stage.path().join("plugins"))?;
    Ok(stage)
}

// Older catalogs may have allowed a default command to shadow an explicit alias.
fn check_export_names<'a>(plugins: impl Iterator<Item = &'a Installed>) -> Result<()> {
    let mut owners = BTreeMap::new();
    for plugin in plugins {
        let info = &plugin.info;
        let name = info.command_name();
        if let Some(other) = owners.insert(name, info) {
            ensure!(
                other.local_command.is_none() && info.local_command.is_none(),
                "命令名 {name} 同时分配给 {} 和 {}，请先用 dm rename 调整命名再导出",
                other.id,
                info.id
            );
        }
    }
    Ok(())
}

pub fn export(config: &Config, destination: &Path, bundle: bool) -> Result<()> {
    check_destination(destination)?;
    let staging = if bundle {
        Some(stage_bundle(destination)?)
    } else {
        None
    };
    let mut entries = Vec::new();

    {
        // Hold a shared catalog lock until all referenced executables have been read.
        let db = Catalog::read(&config.data)?;
        let installed = db.all_installed()?;
        check_export_names(installed.iter())?;
        for item in installed {
            let installed = config.plugins.join(item.executable);
            let hash = if let Some(stage) = &staging {
                let dest = stage.path().join("plugins").join(&item.info.id);
                fs::create_dir_all(parent(&dest))?;
                fs::copy(installed, &dest)?;
                sha256(&dest)?
            } else {
                sha256(&installed)?
            };
            let entry = Entry {
                id: item.info.id,
                legacy_id: item.legacy_id,
                version: Some(item.info.version),
                local_command: item.info.local_command,
                sha256: hash,
                origin: item.origin,
            };
            entry.validate(false)?;
            entries.push(entry);
        }
    }
    let manifest = Manifest::new(TARGET, entries);
    if let Some(stage) = staging {
        let manager = format!("dm{}", std::env::consts::EXE_SUFFIX);
        fs::copy(std::env::current_exe()?, stage.path().join(&manager))?;
        finish_bundle(&stage, destination, &manager, &manifest)?;
    } else {
        let manifest = toml::to_string_pretty(&manifest)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent(destination))?;
        tmp.write_all(manifest.as_bytes())?;
        tmp.persist_noclobber(destination)?;
    }
    outln!("已导出 {}", destination.display())?;
    Ok(())
}

fn finish_bundle(
    stage: &TempDir,
    destination: &Path,
    manager: &str,
    manifest: &Manifest,
) -> Result<()> {
    let dir = stage.path();
    fs::write(dir.join("manifest.toml"), toml::to_string_pretty(manifest)?)?;
    let mut sums = String::new();
    for p in &manifest.plugins {
        sums.push_str(&format!("{}  plugins/{}\n", p.sha256, p.id));
    }
    for name in [manager, "manifest.toml"] {
        sums.push_str(&format!("{}  {name}\n", sha256(&dir.join(name))?));
    }
    fs::write(dir.join("SHA256SUMS"), sums)?;
    fs::rename(dir, destination)?;
    Ok(())
}

// Resolve names under a single catalog lock. Downloads only need the selected snapshot.
fn release_plugins(
    config: &Config,
    ids: Vec<String>,
) -> Result<BTreeMap<String, Option<Installed>>> {
    let db = Catalog::read(&config.data)?;
    let installed = db.all_installed()?;
    let include_all = ids.is_empty();
    let mut selected = BTreeMap::new();
    for selector in ids {
        let id = if selector.starts_with('@') {
            validate_id(&selector)?;
            selector
        } else {
            db.select_installed(&selector)?.info.id
        };
        selected.insert(id, None);
    }
    for plugin in installed {
        if include_all || selected.contains_key(&plugin.info.id) {
            selected.insert(plugin.info.id.clone(), Some(plugin));
        }
    }
    check_export_names(selected.values().flatten())?;
    Ok(selected)
}

async fn download_entry(
    dir: &Path,
    target: &str,
    id: String,
    installed: Option<&Installed>,
) -> Result<Entry> {
    let (repo, tag) = if let Some(item) = installed {
        let tag = item.origin.release_tag.as_deref().with_context(|| {
            format!("{id} 不是 Release 来源，无法选择目标平台程序。可用 --plugin 指定 Release 插件")
        })?;
        (item.origin.source.as_str(), Some(tag))
    } else {
        (discovery::repo_for_id(&id)?, None)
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
    let origin = artifact.into_source(repo)?;
    Ok(Entry {
        id,
        version: installed.map(|p| p.info.version.clone()),
        local_command: installed.and_then(|p| p.info.local_command.clone()),
        legacy_id: installed.and_then(|p| p.legacy_id.clone()),
        sha256: hash_file(&path).await?,
        origin,
    })
}

async fn stage_manager(
    dir: &Path,
    target: &str,
    manager: Option<&Path>,
    format: u32,
) -> Result<&'static str> {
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
        let repo = "guangl/dameng-cli";
        let manager_release = release::lookup(repo, None).await?;
        let version = semver::Version::parse(manager_release.tag_name.trim_start_matches('v'))?;
        let minimum = if format == 3 {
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
    Ok(name)
}

pub async fn release_bundle(
    config: &Config,
    destination: &Path,
    target: &str,
    ids: Vec<String>,
    manager: Option<&Path>,
) -> Result<()> {
    check_destination(destination)?;
    ensure!(
        !target.is_empty()
            && target
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
        "无效的目标平台"
    );
    let plugins = release_plugins(config, ids)?;
    let stage = stage_bundle(destination)?;
    let mut entries = Vec::new();
    for (id, installed) in plugins {
        entries.push(download_entry(stage.path(), target, id, installed.as_ref()).await?);
    }
    let manifest = Manifest::new(target, entries);
    let name = stage_manager(stage.path(), target, manager, manifest.format).await?;
    finish_bundle(&stage, destination, name, &manifest)?;
    outln!("已导出 {}", destination.display())?;
    Ok(())
}
