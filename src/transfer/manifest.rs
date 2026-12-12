use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use super::RestoreInput;
use crate::catalog::{Source, SourceKind, migrate_id, validate_id, validate_local_command};
use crate::sources::{github, release::TARGET};

#[derive(Serialize, Deserialize)]
pub(super) struct Manifest {
    pub(super) format: u32,
    target: String,
    pub(super) plugins: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Entry {
    pub(super) id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) legacy_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) local_command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) version: Option<String>,
    pub(super) sha256: String,
    #[serde(flatten)]
    pub(super) origin: Source,
}

impl Entry {
    pub(super) fn matches_version(&self, version: &str) -> bool {
        self.version.as_deref().is_none_or(|v| v == version)
    }

    pub(super) fn validate(&self, files_override: bool) -> Result<()> {
        validate_id(&self.id)?;
        if let Some(name) = &self.local_command {
            validate_local_command(name)?;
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
            SourceKind::GitHub { url } => {
                github::git_url(url)?;
                if let Some(pin) = origin.pinned_revision() {
                    ensure!(
                        !pin.trim().is_empty(),
                        "{} 的 Git 固定提交不能为空",
                        self.id
                    );
                    if let Some(build) = &origin.build {
                        ensure!(
                            pin == build.revision,
                            "{} 的 Git 固定提交与构建记录不一致，请核对 source 和 build.revision",
                            self.id
                        );
                    }
                }
            }
            SourceKind::Release { repo, .. } => {
                github::git_url(repo)?;
                ensure!(origin.build.is_none(), "Release 记录含有源码构建选项");
            }
            SourceKind::File(path) => ensure!(
                origin.build.is_none()
                    && (path.is_absolute() || (files_override && !path.as_os_str().is_empty())),
                "无效的本地文件来源"
            ),
        }
        Ok(())
    }
}

impl Manifest {
    pub(super) fn new(target: &str, plugins: Vec<Entry>) -> Self {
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
}

pub(super) struct RestoreManifest {
    pub(super) entries: Vec<(Entry, String)>,
    pub(super) aliases: BTreeMap<String, String>,
    pub(super) same_target: bool,
}

impl RestoreManifest {
    pub(super) async fn read(input: &RestoreInput<'_>) -> Result<Self> {
        let manifest_path = match input {
            RestoreInput::Bundle(dir) => dir.join("manifest.toml"),
            RestoreInput::Manifest { path, .. } => path.to_path_buf(),
        };
        let offline = matches!(input, RestoreInput::Bundle(_));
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
            entry.origin.normalize_git_hashes();
            // With --files-dir only the validated plugin ID is joined to the
            // supplied directory. The original path may use another OS syntax.
            entry.validate(
                !same_target && matches!(input, RestoreInput::Manifest { files: Some(_), .. }),
            )?;
            ensure!(
                entry.version.is_some()
                    || (manifest.format == 3
                        && matches!(entry.origin.kind(), SourceKind::Release { .. })),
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
        Ok(Self {
            entries,
            aliases,
            same_target,
        })
    }
}
