use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub description: String,
    pub sql: String,
}

impl Plugin {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.id.is_empty()
                && self.id.bytes().all(|c| c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || c == b'-'
                    || c == b'_')
                && self.id.as_bytes()[0].is_ascii_alphanumeric(),
            "插件 ID 需以小写字母或数字开头，仅允许小写字母、数字、连字符和下划线"
        );
        for (key, value) in [("name", &self.name), ("description", &self.description)] {
            ensure!(
                !value.trim().is_empty() && !value.chars().any(char::is_control),
                "{key} 需为非空单行文本"
            );
        }
        ensure!(!self.sql.trim().is_empty(), "sql 不能为空");
        Ok(())
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    disabled: BTreeSet<String>,
    custom: BTreeMap<String, Plugin>,
}

#[derive(Deserialize)]
struct Builtins {
    plugins: Vec<Plugin>,
}

pub struct Catalog {
    builtins: BTreeMap<String, Plugin>,
    state: State,
}

impl Catalog {
    pub fn load(path: &Path) -> Result<Self> {
        let manifest: Builtins = toml::from_str(include_str!("builtins.toml"))?;
        let builtins = manifest
            .plugins
            .into_iter()
            .map(|p| (p.id.clone(), p))
            .collect();
        let state = match fs::read_to_string(path) {
            Ok(text) => {
                toml::from_str(&text).with_context(|| format!("无法解析 {}", path.display()))?
            }
            Err(error) if error.kind() == ErrorKind::NotFound => State::default(),
            Err(error) => {
                return Err(error).with_context(|| format!("无法读取 {}", path.display()));
            }
        };
        Ok(Self { builtins, state })
    }

    pub fn list(&self) -> impl Iterator<Item = &Plugin> {
        self.builtins.values().chain(self.state.custom.values())
    }

    pub fn get(&self, id: &str) -> Result<&Plugin> {
        self.builtins
            .get(id)
            .or_else(|| self.state.custom.get(id))
            .with_context(|| format!("找不到插件 {id}"))
    }

    pub fn active(&self, id: &str) -> Result<&Plugin> {
        let plugin = self.get(id)?;
        ensure!(self.enabled(id), "{id} 已停用，使用 enable 启用");
        Ok(plugin)
    }

    pub fn is_builtin(&self, id: &str) -> bool {
        self.builtins.contains_key(id)
    }

    pub fn enabled(&self, id: &str) -> bool {
        !self.state.disabled.contains(id)
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<()> {
        self.get(id)?;
        if enabled {
            self.state.disabled.remove(id);
        } else {
            self.state.disabled.insert(id.to_owned());
        }
        Ok(())
    }

    pub fn install(&mut self, plugin: Plugin, replace: bool) -> Result<()> {
        plugin.validate()?;
        let id = &plugin.id;
        ensure!(
            !self.is_builtin(id),
            "{id} 是内置插件，请为自定义版本选择新 ID"
        );
        ensure!(
            replace || !self.state.custom.contains_key(id),
            "{id} 已安装，更新请使用 --replace"
        );
        self.state.custom.insert(id.clone(), plugin);
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        ensure!(!self.is_builtin(id), "内置插件可用 disable 停用");
        self.state
            .custom
            .remove(id)
            .with_context(|| format!("找不到插件 {id}"))?;
        self.state.disabled.remove(id);
        Ok(())
    }
}

// Only writers take the lock. Readers see the previous or the new complete file.
pub fn update(dir: &Path, change: impl FnOnce(&mut Catalog) -> Result<()>) -> Result<()> {
    fs::create_dir_all(dir)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("catalog.lock"))?;
    lock.lock()?;
    let path = dir.join("catalog.toml");
    let mut catalog = Catalog::load(&path)?;
    change(&mut catalog)?;
    let mut temp = NamedTempFile::new_in(dir)?;
    temp.write_all(toml::to_string_pretty(&catalog.state)?.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
}
