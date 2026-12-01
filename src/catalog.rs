use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::builtin;

#[derive(Serialize, Deserialize, Clone)]
pub struct PluginInfo {
    pub api_version: u32,
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
}

impl PluginInfo {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.api_version == 1,
            "不支持插件接口版本 {}",
            self.api_version
        );
        ensure!(
            self.id
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && self.id.bytes().all(|c| c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || matches!(c, b'-' | b'_')),
            "无效的插件 ID"
        );
        for value in [&self.name, &self.description, &self.version] {
            ensure!(
                !value.trim().is_empty() && !value.chars().any(char::is_control),
                "插件名称、说明和版本需为非空单行文本"
            );
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub struct Installed {
    pub info: PluginInfo,
    pub source: String,
    pub executable: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Catalog {
    pub disabled: BTreeSet<String>,
    pub custom: BTreeMap<String, Installed>,
}

impl Catalog {
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join("catalog-v2.toml");
        let catalog: Self = match fs::read_to_string(&path) {
            Ok(text) => {
                toml::from_str(&text).with_context(|| format!("无法解析 {}", path.display()))?
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                // Keep v1 script definitions intact. Only built-in IDs have the same meaning.
                #[derive(Deserialize)]
                struct Legacy {
                    disabled: BTreeSet<String>,
                }
                let disabled = match fs::read_to_string(dir.join("catalog.toml")) {
                    Ok(s) => toml::from_str::<Legacy>(&s)?
                        .disabled
                        .into_iter()
                        .filter(|id| builtin::find(id).is_some())
                        .collect(),
                    Err(e) if e.kind() == ErrorKind::NotFound => BTreeSet::new(),
                    Err(e) => return Err(e.into()),
                };
                Self {
                    disabled,
                    ..Self::default()
                }
            }
            Err(e) => return Err(e.into()),
        };
        for (id, item) in &catalog.custom {
            item.info.validate()?;
            ensure!(
                id == &item.info.id && builtin::find(id).is_none(),
                "插件记录 ID 冲突"
            );
            ensure!(
                Path::new(&item.executable)
                    .file_name()
                    .and_then(|s| s.to_str())
                    == Some(&item.executable)
                    && item.executable.starts_with("plugin-"),
                "无效的插件程序路径"
            );
        }
        Ok(catalog)
    }

    pub fn info(&self, id: &str) -> Result<PluginInfo> {
        builtin::find(id)
            .map(|p| p.info())
            .or_else(|| self.custom.get(id).map(|p| p.info.clone()))
            .with_context(|| format!("找不到插件 {id}"))
    }

    pub fn check_active(&self, id: &str) -> Result<()> {
        self.info(id)?;
        ensure!(!self.disabled.contains(id), "{id} 已停用，使用 enable 启用");
        Ok(())
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        let mut temp = NamedTempFile::new_in(dir)?;
        temp.write_all(toml::to_string_pretty(self)?.as_bytes())?;
        temp.as_file().sync_all()?;
        temp.persist(dir.join("catalog-v2.toml"))?;
        Ok(())
    }
}

pub fn bin_dir(dir: &Path) -> PathBuf {
    dir.join("bin")
}

pub fn lock(dir: &Path, shared: bool) -> Result<File> {
    fs::create_dir_all(dir)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("catalog.lock"))?;
    if shared {
        file.lock_shared()?;
    } else {
        file.lock()?;
    }
    Ok(file)
}

pub fn update(dir: &Path, change: impl FnOnce(&mut Catalog) -> Result<()>) -> Result<()> {
    let _lock = lock(dir, false)?;
    let mut catalog = Catalog::load(dir)?;
    change(&mut catalog)?;
    catalog.save(dir)
}
