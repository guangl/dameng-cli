use std::collections::{BTreeMap, BTreeSet};

use crate::hooks::Hook;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use duckdb::{Connection, OptionalExt, Row, params};
use serde::{Deserialize, Serialize};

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

pub fn is_builtin(name: &str) -> bool {
    use clap::CommandFactory;
    let mut cli = crate::cli::Cli::command();
    cli.build();
    cli.find_subcommand(name).is_some()
}

fn validate_command(command: &str) -> Result<()> {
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

pub fn validate_local_command(name: &str) -> Result<()> {
    validate_command(name)?;
    ensure!(!is_builtin(name), "{name} 是 dm 内置命令");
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
            .strip_prefix("https://github.com/")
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

impl Source {
    pub fn file(path: &Path) -> Result<Self> {
        Ok(Self {
            source: path.to_str().context("插件来源路径需要 UTF-8")?.into(),
            build: None,
            release_tag: None,
        })
    }
    pub fn kind(&self) -> &'static str {
        if self.release_tag.is_some() {
            "release"
        } else if self.source.starts_with("https://github.com/") {
            "github"
        } else {
            "file"
        }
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

const SCHEMA_VERSION: u32 = 9;
const CREATE_HISTORY: &str = "CREATE TABLE previous_plugins AS SELECT * FROM plugins LIMIT 0";
pub const DATABASE: &str = "plugins.duckdb";
const INFO: &str = "id, api_version, name, description, version, capabilities";
const SOURCE_COLUMNS: &str = "source, executable, revision, package, bin, checked_at, latest, release_tag, legacy_id, legacy_data_dir";

pub struct Catalog {
    // Drop the database handle before releasing the cross-process lock.
    pub conn: Connection,
    _lock: File,
}

fn info_row(r: &Row<'_>) -> duckdb::Result<PluginInfo> {
    Ok(PluginInfo {
        id: r.get(0)?,
        local_command: r.get("local_command")?,
        api_version: r.get(1)?,
        name: r.get(2)?,
        description: r.get(3)?,
        version: r.get(4)?,
        capabilities: toml::from_str(&r.get::<_, String>(5)?).map_err(|err| {
            duckdb::Error::FromSqlConversionFailure(5, duckdb::types::Type::Text, Box::new(err))
        })?,
    })
}

fn installed_row(r: &Row<'_>) -> duckdb::Result<Installed> {
    let build = match r.get::<_, Option<String>>(8)? {
        Some(revision) => Some(GitBuild {
            revision,
            package: r.get(9)?,
            bin: r.get(10)?,
        }),
        None => None,
    };
    let index = match r.get::<_, Option<u64>>(11)? {
        Some(checked_at) => Some(SourceIndex {
            checked_at,
            latest: r.get(12)?,
        }),
        None => None,
    };
    Ok(Installed {
        info: info_row(r)?,
        origin: Source {
            source: r.get(6)?,
            build,
            release_tag: r.get(13)?,
        },
        executable: r.get(7)?,
        legacy_id: r.get(14)?,
        legacy_data_dir: r.get(15)?,
        index,
    })
}

impl Installed {
    pub fn data_id(&self) -> &str {
        if self.legacy_data_dir {
            self.info.id.split_once('/').expect("validated plugin ID").1
        } else {
            &self.info.id
        }
    }

    fn validate(&self) -> Result<()> {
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

    pub fn write(&self, conn: &Connection) -> Result<()> {
        self.validate()?;
        let info = &self.info;
        let build = self.origin.build.as_ref();
        let index = self.index.as_ref();
        conn.prepare_cached("INSERT OR REPLACE INTO plugins
            (id,api_version,name,description,version,origin,source,executable,revision,package,bin,checked_at,latest,release_tag,capabilities,legacy_id,legacy_data_dir,local_command)
            VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?.execute(params![info.id,info.api_version,info.name,
            info.description,info.version,self.origin.kind(),self.origin.source,self.executable,
            build.map(|b| &b.revision),build.and_then(|b| b.package.as_ref()),build.and_then(|b| b.bin.as_ref()),
            index.map(|i| i.checked_at),index.map(|i| &i.latest),&self.origin.release_tag, toml::to_string(&info.capabilities)?,&self.legacy_id,self.legacy_data_dir,&info.local_command])?;
        Ok(())
    }
}

impl Catalog {
    pub async fn lookup(data: &Path, id: &str) -> Result<Option<Installed>> {
        let data = data.to_owned();
        let id = id.to_owned();
        crate::blocking(move || Self::read(&data)?.installed(&id)).await
    }

    fn connect(dir: &Path, read_only: bool) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("catalog.lock"))?;
        let config = duckdb::Config::default().threads(1)?;
        let config = if read_only {
            lock.lock_shared()?;
            config.access_mode(duckdb::AccessMode::ReadOnly)?
        } else {
            lock.lock()?;
            config
        };
        let path = dir.join(DATABASE);
        let conn = Connection::open_with_flags(&path, config)
            .with_context(|| format!("无法打开 {}", path.display()))?;
        Ok(Self { conn, _lock: lock })
    }

    // Tab completion must never create or migrate a catalog, or wait for a writer.
    pub fn for_completion(dir: &Path) -> Result<Self> {
        let lock = File::open(dir.join("catalog.lock"))?;
        lock.try_lock_shared()?;
        let config = duckdb::Config::default()
            .threads(1)?
            .access_mode(duckdb::AccessMode::ReadOnly)?;
        let conn = Connection::open_with_flags(dir.join(DATABASE), config)?;
        Ok(Self { conn, _lock: lock })
    }

    pub fn list_if_present(dir: &Path) -> Result<Vec<(PluginInfo, String)>> {
        if dir.join(DATABASE).try_exists()? || dir.join("catalog-v2.toml").try_exists()? {
            return Self::read(dir)?.list();
        }
        Ok(Vec::new())
    }

    // Existing catalogs can be queried alongside other read-only DuckDB clients.
    pub fn read(dir: &Path) -> Result<Self> {
        if dir.join(DATABASE).try_exists()? {
            let db = Self::connect(dir, true)?;
            if db.schema_version()? == Some(SCHEMA_VERSION) {
                return Ok(db);
            }
        }
        Self::open(dir)
    }

    fn schema_version(&self) -> Result<Option<u32>> {
        match self
            .conn
            .query_row("SELECT schema_version FROM dm_catalog_meta", [], |r| {
                r.get(0)
            }) {
            Ok(version) => Ok(Some(version)),
            Err(err) => {
                let exists: bool = self.conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM duckdb_tables()
                    WHERE schema_name='main' AND table_name='dm_catalog_meta')",
                    [],
                    |r| r.get(0),
                )?;
                if exists {
                    return Err(err.into());
                }
                Ok(None)
            }
        }
    }

    pub fn open(dir: &Path) -> Result<Self> {
        let mut db = Self::connect(dir, false)?;
        match db.schema_version()? {
            Some(SCHEMA_VERSION) => {}
            Some(version @ 5..=8) => {
                let tx = db.conn.transaction()?;
                if version < 7 {
                    tx.execute_batch("ALTER TABLE plugins ADD COLUMN local_command VARCHAR")?;
                }
                if (6..=7).contains(&version) {
                    tx.execute_batch("DROP TABLE command_preferences")?;
                }
                tx.execute_batch(CREATE_HISTORY)?;
                tx.execute(
                    "UPDATE dm_catalog_meta SET schema_version=?",
                    [SCHEMA_VERSION],
                )?;
                tx.commit()?;
            }
            Some(1..=4) => db.initialize(dir, true)?,
            None => db.initialize(dir, false)?,
            Some(version) => anyhow::bail!("不支持插件数据库结构版本 {version}"),
        }
        Ok(db)
    }

    fn initialize(&mut self, dir: &Path, migrate_tables: bool) -> Result<()> {
        let tx = self.conn.transaction()?;
        if migrate_tables {
            tx.execute_batch(
                "ALTER TABLE plugins RENAME TO plugins_old;
                              DROP TABLE dm_catalog_meta;",
            )?;
        }
        tx.execute_batch(include_str!("catalog.sql"))?;
        if migrate_tables {
            tx.execute_batch(
                "INSERT INTO plugins BY NAME SELECT * FROM plugins_old WHERE origin <> 'builtin';
                              DROP TABLE plugins_old;",
            )?;
            let mut stmt = tx.prepare("SELECT id, source FROM plugins")?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<duckdb::Result<Vec<_>>>()?;
            drop(stmt);
            for (id, source) in rows {
                let scoped = migrate_id(&id, &source)?;
                if scoped != id {
                    tx.execute(
                        "UPDATE plugins SET id=?, legacy_id=id, legacy_data_dir=true WHERE id=?",
                        params![scoped, id],
                    )?;
                }
            }
        } else {
            #[derive(Deserialize)]
            struct LegacyCatalog {
                custom: BTreeMap<String, Installed>,
            }
            let legacy = dir.join("catalog-v2.toml");
            match fs::read_to_string(&legacy) {
                Ok(text) => {
                    let old: LegacyCatalog = toml::from_str(&text)
                        .with_context(|| format!("无法迁移 {}", legacy.display()))?;
                    let mut ids = BTreeSet::new();
                    for (id, mut plugin) in old.custom {
                        ensure!(id == plugin.info.id, "插件记录 ID 不一致");
                        plugin.info.id = migrate_id(&id, &plugin.origin.source)?;
                        plugin.legacy_data_dir = id != plugin.info.id;
                        plugin.legacy_id = (id != plugin.info.id).then_some(id);
                        ensure!(
                            ids.insert(plugin.info.id.clone()),
                            "迁移后插件 ID 重复：{}",
                            plugin.info.id
                        );
                        plugin.write(&tx)?;
                    }
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        tx.execute_batch(CREATE_HISTORY)?;
        tx.execute("INSERT INTO dm_catalog_meta VALUES (?)", [SCHEMA_VERSION])?;
        tx.commit()?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<(PluginInfo, String)>> {
        let mut q = self.conn.prepare(&format!(
            "SELECT {INFO},origin,local_command FROM plugins ORDER BY id"
        ))?;
        Ok(q.query_map([], |r| Ok((info_row(r)?, r.get(6)?)))?
            .collect::<duckdb::Result<_>>()?)
    }

    pub fn check_local_command(&self, id: &str, name: &str) -> Result<()> {
        validate_local_command(name)?;
        if let Some((other, _)) = self
            .list()?
            .into_iter()
            .find(|(info, _)| info.id != id && info.command_name() == name)
        {
            anyhow::bail!("命令名 {name} 已被 {} 使用", other.id);
        }
        Ok(())
    }

    pub fn check_restore_command(&self, incoming: &PluginInfo) -> Result<()> {
        if let Some(alias) = &incoming.local_command {
            return self.check_local_command(&incoming.id, alias);
        }
        let name = incoming.command_name();
        if let Some((owner, _)) = self
            .list()?
            .into_iter()
            .find(|(info, _)| info.id != incoming.id && info.local_command.as_deref() == Some(name))
        {
            anyhow::bail!(
                "命令名 {name} 已被 {} 用作本地命令，无法恢复 {}",
                owner.id,
                incoming.id
            );
        }
        Ok(())
    }

    pub fn rename_command(
        &self,
        data: &Path,
        selector: &str,
        name: Option<&str>,
    ) -> Result<String> {
        let mut plugin = self.select_installed(selector)?;
        let id = &plugin.info.id;
        let _lock = crate::hooks::lock(data, id)?;
        if let Some(name) = name {
            self.check_local_command(id, name)?;
        }
        self.conn.execute(
            "UPDATE plugins SET local_command=? WHERE id=?",
            params![name, id],
        )?;
        plugin.info.local_command = name.map(str::to_owned);
        Ok(plugin.info.command_name().to_owned())
    }

    pub fn resolve_command(&self, selector: &str) -> Result<Option<Installed>> {
        let scoped = selector.starts_with('@');
        if scoped {
            validate_id(selector)?;
        } else {
            validate_command(selector)?;
        }

        let plugins = self.list()?;
        let command = if scoped {
            let Some((info, _)) = plugins.iter().find(|(info, _)| info.id == selector) else {
                return Ok(None);
            };
            info.command_name()
        } else {
            selector
        };

        let ids: Vec<_> = plugins
            .iter()
            .filter(|(info, _)| info.command_name() == command)
            .map(|(info, _)| info.id.as_str())
            .collect();
        match ids.as_slice() {
            [] => Ok(None),
            [id] if !is_builtin(command) => self.installed(id),
            [id] => anyhow::bail!(
                "插件 {id} 的执行名 {command} 与 dm 内置命令重名，请先运行 dm rename {id} <新命令名>"
            ),
            [first, ..] => anyhow::bail!(
                "多个插件使用执行名 {command}：{}。请先用 dm rename {first} <新命令名> 改名，直到执行名唯一。",
                ids.join("、")
            ),
        }
    }

    /// Management selectors address an explicit ID even if its execution name collides.
    pub fn select_installed(&self, selector: &str) -> Result<Installed> {
        let plugin = if selector.starts_with('@') {
            self.installed(selector)?
        } else {
            let matches: Vec<_> = self
                .list()?
                .into_iter()
                .filter(|(info, _)| info.command_name() == selector)
                .map(|(info, _)| info.id)
                .collect();
            match matches.as_slice() {
                [] => None,
                [id] => self.installed(id)?,
                _ => anyhow::bail!(
                    "命令名 {selector} 对应多个插件，请指定完整 ID：{}",
                    matches.join("、")
                ),
            }
        };
        plugin.with_context(|| format!("找不到已安装的插件 {selector}"))
    }

    pub fn installed(&self, id: &str) -> Result<Option<Installed>> {
        read_install(&self.conn, "plugins", id)
    }

    // Rotate the recovery record inside the caller's catalog transaction.
    pub fn write_install(&self, install: &Installed, save_current: bool) -> Result<Option<String>> {
        let mut obsolete = None;
        if save_current {
            let id = &install.info.id;
            obsolete = take_previous(&self.conn, id)?.map(|previous| previous.executable);
            self.conn.execute(
                "INSERT INTO previous_plugins BY NAME SELECT * FROM plugins WHERE id=?",
                [id],
            )?;
        }
        install.write(&self.conn)?;
        Ok(obsolete)
    }

    pub fn uninstall(&mut self, id: &str) -> Result<Option<String>> {
        let tx = self.conn.transaction()?;
        let previous = take_previous(&tx, id)?;
        tx.execute("DELETE FROM plugins WHERE id=?", [id])?;
        tx.commit()?;
        Ok(previous.map(|p| p.executable))
    }

    pub fn all_installed(&self) -> Result<Vec<Installed>> {
        let mut q = self.conn.prepare(&format!(
            "SELECT {INFO},{SOURCE_COLUMNS},local_command FROM plugins ORDER BY id"
        ))?;
        let rows = q
            .query_map([], installed_row)?
            .collect::<duckdb::Result<Vec<_>>>()?;
        for item in &rows {
            item.validate()?;
        }
        Ok(rows)
    }
}

fn read_install(conn: &Connection, table: &str, id: &str) -> Result<Option<Installed>> {
    validate_id(id)?;
    let plugin = conn
        .query_row(
            &format!("SELECT {INFO},{SOURCE_COLUMNS},local_command FROM {table} WHERE id=?"),
            [id],
            installed_row,
        )
        .optional()?;
    if let Some(item) = &plugin {
        item.validate()?;
    }
    Ok(plugin)
}

pub fn take_previous(conn: &Connection, id: &str) -> Result<Option<Installed>> {
    let previous = read_install(conn, "previous_plugins", id)?;
    conn.execute("DELETE FROM previous_plugins WHERE id=?", [id])?;
    Ok(previous)
}
