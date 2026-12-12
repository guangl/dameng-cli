use std::collections::BTreeSet;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use super::RestoreInput;
use crate::catalog::{Source, SourceKind, migrate_id, validate_id, validate_local_command};
use crate::sources::{
    github,
    release::{self, TARGET},
};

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

    fn validate(&self, files_override: bool) -> Result<()> {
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
                github::repo_slug(url)?;
                github::validate_pin(origin)?;
            }
            SourceKind::Release { repo, tag } => {
                github::repo_slug(repo)?;
                release::validate_tag(tag)?;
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
    pub(super) fn new(target: &str, plugins: Vec<Entry>) -> Result<Self> {
        // Older managers must reject records whose command name or version semantics they cannot preserve.
        let format = if plugins
            .iter()
            .any(|p| p.local_command.is_some() || p.version.is_none())
        {
            3
        } else {
            2
        };
        let manifest = Self {
            format,
            target: target.into(),
            plugins,
        };
        manifest.validate(false)?;
        Ok(manifest)
    }

    // Both directions use the same rules. Never publish a manifest the reader
    // would reject, even when the source catalog predates these checks.
    fn validate(&self, files_override: bool) -> Result<()> {
        let mut ids = BTreeSet::new();
        let mut aliases = BTreeSet::new();
        for entry in &self.plugins {
            entry
                .validate(files_override)
                .with_context(|| format!("检查清单中的插件 {}", entry.id))?;
            ensure!(
                entry.version.is_some()
                    || (self.format == 3
                        && matches!(entry.origin.kind(), SourceKind::Release { .. })),
                "清单缺少插件版本"
            );
            if let Some(alias) = &entry.local_command {
                ensure!(aliases.insert(alias), "清单中命令名 {alias} 重复");
            }
            ensure!(ids.insert(&entry.id), "清单中插件 {} 重复", entry.id);
        }
        Ok(())
    }
}

pub(super) struct RestoreManifest {
    pub(super) entries: Vec<(Entry, String)>,
    pub(super) same_target: bool,
}

impl RestoreManifest {
    pub(super) async fn read(input: &RestoreInput<'_>) -> Result<Self> {
        let manifest_path = match input {
            RestoreInput::Bundle(dir) => dir.join("manifest.toml"),
            RestoreInput::Manifest { path, .. } => path.to_path_buf(),
        };
        let offline = matches!(input, RestoreInput::Bundle(_));
        let mut manifest: Manifest = toml::from_str(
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
        if manifest.format == 1 {
            for entry in &mut manifest.plugins {
                let id = migrate_id(&entry.id, &entry.origin.source)?;
                entry.legacy_id = (entry.id != id).then(|| std::mem::replace(&mut entry.id, id));
            }
        }
        for entry in &mut manifest.plugins {
            entry.origin.normalize_git_hashes();
        }
        // Only the plugin ID is used under the supplied directory on this platform.
        manifest.validate(
            !same_target && matches!(input, RestoreInput::Manifest { files: Some(_), .. }),
        )?;
        let entries = manifest
            .plugins
            .into_iter()
            .map(|entry| {
                // v1 bundles used the original unscoped filename. Newer formats
                // always use the scoped ID, even if the binary reports a legacy ID.
                let relative = if manifest.format == 1 {
                    entry.legacy_id.as_ref().unwrap_or(&entry.id)
                } else {
                    &entry.id
                }
                .clone();
                (entry, relative)
            })
            .collect();
        Ok(Self {
            entries,
            same_target,
        })
    }
}
