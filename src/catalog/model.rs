use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::plugins::hooks::Hook;

const GITHUB_PREFIX: &str = "https://github.com/";

#[derive(Serialize, Deserialize, Clone)]
pub struct PluginInfo {
    pub api_version: u32,
    pub id: String,
    #[serde(skip)]
    pub local_command: Option<String>,
    pub name: String,
    pub description: String,
    pub version: String,
    #[serde(flatten)]
    pub capabilities: Capabilities,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Capabilities {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub hooks: BTreeSet<Hook>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub config: BTreeMap<String, ConfigItem>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ConfigItem {
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<toml::Value>,
}

impl PluginInfo {
    pub fn command_name(&self) -> &str {
        self.local_command
            .as_deref()
            .or(self.capabilities.command.as_deref())
            .unwrap_or_else(|| self.id.rsplit('/').next().unwrap_or(&self.id))
    }

    pub fn validate(&self) -> Result<()> {
        validate_id(&self.id)?;
        self.validate_fields()
    }

    pub fn validate_fields(&self) -> Result<()> {
        ensure!(
            self.api_version == 1,
            "不支持插件接口版本 {}",
            self.api_version
        );
        if let Some(command) = &self.capabilities.command {
            validate_command(command)?;
        }
        if let Some(example) = &self.capabilities.example {
            ensure!(
                !example.trim().is_empty() && !example.chars().any(char::is_control),
                "插件用法示例 example 需为非空单行参数文本"
            );
        }
        for value in [&self.name, &self.description, &self.version] {
            ensure!(
                !value.trim().is_empty() && !value.chars().any(char::is_control),
                "插件名称、说明和版本需为非空单行文本"
            );
        }
        Ok(())
    }
}

fn valid_component(value: &str) -> bool {
    value
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
}

pub(super) fn validate_command(command: &str) -> Result<()> {
    ensure!(
        command
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
            && command
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-+".contains(&c)),
        "无效的插件命令名 {command:?}"
    );
    Ok(())
}

pub fn validate_id(id: &str) -> Result<()> {
    ensure!(
        id.strip_prefix('@')
            .and_then(|s| s.split_once('/'))
            .is_some_and(|(author, name)| valid_component(author) && valid_component(name)),
        "无效的插件 ID {id:?}，需要 @作者名/插件名（两段均以小写字母或数字开头，可包含 - 和 _）"
    );
    Ok(())
}

// Only old catalogs, upgrades and restores may supply a bare metadata ID.
pub fn migrate_id(id: &str, source: &str) -> Result<String> {
    if valid_component(id) {
        let owner = source
            .strip_prefix(GITHUB_PREFIX)
            .and_then(|repo| repo.split_once('/'))
            .map_or_else(
                || "local".to_owned(),
                |(owner, _)| owner.to_ascii_lowercase(),
            );
        let scoped = format!("@{owner}/{id}");
        validate_id(&scoped)?;
        Ok(scoped)
    } else {
        validate_id(id)?;
        Ok(id.to_owned())
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GitBuild {
    pub revision: String,
    pub package: Option<String>,
    pub bin: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceIndex {
    pub checked_at: u64,
    pub latest: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub source: String,
    pub build: Option<GitBuild>,
    pub release_tag: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceKind<'a> {
    File(&'a Path),
    GitHub { url: &'a str },
    Release { repo: &'a str, tag: &'a str },
}

impl SourceKind<'_> {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File(_) => "file",
            Self::GitHub { .. } => "github",
            Self::Release { .. } => "release",
        }
    }
}

impl fmt::Display for SourceKind<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Source {
    pub fn file(path: &Path) -> Result<Self> {
        Ok(Self {
            source: path.to_str().context("插件来源路径需要 UTF-8")?.into(),
            build: None,
            release_tag: None,
        })
    }

    pub fn kind(&self) -> SourceKind<'_> {
        if let Some(tag) = self.release_tag.as_deref() {
            SourceKind::Release {
                repo: &self.source,
                tag,
            }
        } else if let Some(url) = self.github_repo() {
            SourceKind::GitHub { url }
        } else {
            SourceKind::File(Path::new(&self.source))
        }
    }

    pub fn github_repo(&self) -> Option<&str> {
        self.source.starts_with(GITHUB_PREFIX).then(|| {
            self.source
                .split_once('@')
                .map_or(self.source.as_str(), |(url, _)| url)
        })
    }

    // Keep repository paths and legacy ref names case-sensitive.
    pub fn normalize_git_hashes(&mut self) {
        fn normalize(value: &mut str) {
            if (4..=64).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_hexdigit()) {
                value.make_ascii_lowercase();
            }
        }
        if self.github_repo().is_none() || self.release_tag.is_some() {
            return;
        }
        if let Some(at) = self.source.find('@') {
            normalize(&mut self.source[at + 1..]);
        }
        if let Some(build) = &mut self.build {
            normalize(&mut build.revision);
        }
    }

    pub fn pinned_revision(&self) -> Option<&str> {
        let repo = self.source.strip_prefix(GITHUB_PREFIX)?;
        repo.split_once('@').map(|(_, revision)| revision)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Installed {
    pub info: PluginInfo,
    #[serde(flatten)]
    pub origin: Source,
    pub executable: String,
    #[serde(skip)]
    pub legacy_id: Option<String>,
    #[serde(skip)]
    pub legacy_data_dir: bool,
    pub index: Option<SourceIndex>,
}

impl Installed {
    pub fn data_id(&self) -> &str {
        if self.legacy_data_dir {
            self.info.id.split_once('/').expect("validated plugin ID").1
        } else {
            &self.info.id
        }
    }

    pub(super) fn validate(&self) -> Result<()> {
        self.info.validate()?;
        if let Some(legacy) = &self.legacy_id {
            ensure!(
                valid_component(legacy)
                    && self
                        .info
                        .id
                        .split_once('/')
                        .is_some_and(|(_, name)| name == legacy),
                "旧插件 ID 与完整 ID 不符"
            );
        }
        ensure!(
            Path::new(&self.executable)
                .file_name()
                .and_then(|s| s.to_str())
                == Some(&self.executable)
                && self.executable.starts_with("plugin-"),
            "无效的插件程序路径"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_sources_distinguish_file_names_git_pins_and_release_tags() {
        let path = Path::new("plugin@2");
        let file = Source::file(path).unwrap();
        assert_eq!(file.kind(), SourceKind::File(path));
        assert_eq!(file.pinned_revision(), None);

        let url = "https://github.com/Owner/tool.git";
        let git = Source {
            source: format!("{url}@refs/tags/v2"),
            build: None,
            release_tag: None,
        };
        assert_eq!(git.kind(), SourceKind::GitHub { url });
        assert_eq!(git.pinned_revision(), Some("refs/tags/v2"));

        let release = Source {
            source: url.into(),
            build: None,
            release_tag: Some("v2".into()),
        };
        assert_eq!(
            release.kind(),
            SourceKind::Release {
                repo: url,
                tag: "v2"
            }
        );
        assert_eq!(release.pinned_revision(), None);
    }
}
