use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::catalog::{Catalog, Source, migrate_id, validate_id};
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
    version: String,
    sha256: String,
    #[serde(flatten)]
    origin: Source,
}

impl Entry {
    fn validate(&self) -> Result<()> {
        validate_id(&self.id)?;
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
    let mut checksums = String::new();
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
                let hash = sha256(&dest)?;
                checksums.push_str(&format!("{hash}  {rel}\n"));
                hash
            } else {
                sha256(&installed)?
            };
            entries.push(Entry {
                id: item.info.id,
                legacy_id: item.legacy_id,
                version: item.info.version,
                sha256: hash,
                origin: item.origin,
            });
        }
    }
    let manifest = toml::to_string_pretty(&Manifest {
        format: 2,
        target: TARGET.into(),
        plugins: entries,
    })?;
    if let Some(stage) = staging {
        let dir = stage.path();
        let manager = format!("{}{}", env!("CARGO_BIN_NAME"), std::env::consts::EXE_SUFFIX);
        fs::copy(std::env::current_exe()?, dir.join(&manager))?;
        fs::write(dir.join("manifest.toml"), manifest)?;
        for name in [&manager[..], "manifest.toml"] {
            checksums.push_str(&format!("{}  {name}\n", sha256(&dir.join(name))?));
        }
        fs::write(dir.join("SHA256SUMS"), checksums)?;
        fs::rename(dir, destination)?;
    } else {
        let mut tmp = tempfile::NamedTempFile::new_in(parent(destination))?;
        tmp.write_all(manifest.as_bytes())?;
        tmp.persist_noclobber(destination)?;
    }
    println!("已导出 {}", destination.display());
    Ok(())
}

pub async fn restore(
    config: &Config,
    path: &Path,
    offline: bool,
    files: Option<&Path>,
    replace: bool,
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
        matches!(manifest.format, 1 | 2),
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
    let mut entries = Vec::new();
    for mut entry in manifest.plugins {
        let relative_path = entry.id.clone();
        if manifest.format == 1 {
            entry.id = migrate_id(&entry.id, &entry.origin.source)?;
            entry.legacy_id = (relative_path != entry.id).then(|| relative_path.clone());
        }
        entry.validate()?;
        ensure!(ids.insert(entry.id.clone()), "清单中插件 {} 重复", entry.id);
        entries.push((entry, relative_path));
    }
    let mut pending = Vec::new();
    for (entry, relative_path) in &entries {
        let origin = &entry.origin;
        let previous = Catalog::lookup(&config.data, &entry.id).await?;
        let existing_matches = if let Some(old) = &previous {
            let binary = config.plugins.join(&old.executable);
            let origin_matches =
                &old.origin == origin && (offline || origin.kind() != "file" || files.is_none());
            origin_matches
                && old.info.version == entry.version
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
            candidate.info.id == entry.id && candidate.info.version == entry.version,
            "插件元数据与清单不匹配：预期 {} {}",
            entry.id,
            entry.version
        );
        if let Some(old) = &previous {
            let installed = config.plugins.join(&old.executable);
            if old.origin == actual_origin
                && old.info.version == entry.version
                && installed.is_file()
                && candidate.same_binary(&installed).await?
            {
                println!("{} 已安装", entry.id);
                continue;
            }
            ensure!(replace, "{} 已安装且与清单不同，需要 --replace", entry.id);
        }
        pending.push((
            candidate,
            actual_origin,
            install::Publish::Restore(previous, legacy_id),
        ));
    }
    for (candidate, origin, mode) in pending {
        let id = candidate.publish(config, origin, mode).await?;
        println!("已恢复 {id}");
    }
    Ok(())
}
