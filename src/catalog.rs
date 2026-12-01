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
    pub name: String,
    pub description: String,
    pub version: String,
    #[serde(flatten)]
    pub capabilities: Capabilities,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Capabilities {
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
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.api_version == 1,
            "不支持插件接口版本 {}",
            self.api_version
        );
        validate_id(&self.id)?;
        for value in [&self.name, &self.description, &self.version] {
            ensure!(
                !value.trim().is_empty() && !value.chars().any(char::is_control),
                "插件名称、说明和版本需为非空单行文本"
            );
        }
        Ok(())
    }
}

pub fn validate_id(id: &str) -> Result<()> {
    ensure!(
        id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            && id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_')),
        "无效的插件 ID"
    );
    Ok(())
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
    pub index: Option<SourceIndex>,
}

const SCHEMA_VERSION: u32 = 4;
pub const DATABASE: &str = "plugins.duckdb";
const INFO: &str = "id, api_version, name, description, version, capabilities";
const SOURCE_COLUMNS: &str =
    "source, executable, revision, package, bin, checked_at, latest, release_tag";

pub struct Catalog {
    // Drop the database handle before releasing the cross-process lock.
    pub conn: Connection,
    _lock: File,
}

fn info_row(r: &Row<'_>) -> duckdb::Result<PluginInfo> {
    Ok(PluginInfo {
        id: r.get(0)?,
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
        index,
    })
}

impl Installed {
    fn validate(&self) -> Result<()> {
        self.info.validate()?;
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
            (id,api_version,name,description,version,origin,source,executable,revision,package,bin,checked_at,latest,release_tag,capabilities)
            VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?.execute(params![info.id,info.api_version,info.name,
            info.description,info.version,self.origin.kind(),self.origin.source,self.executable,
            build.map(|b| &b.revision),build.and_then(|b| b.package.as_ref()),build.and_then(|b| b.bin.as_ref()),
            index.map(|i| i.checked_at),index.map(|i| &i.latest),&self.origin.release_tag,toml::to_string(&info.capabilities)?])?;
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
            Some(1..=3) => db.initialize(dir, true)?,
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
                    for (id, plugin) in old.custom {
                        ensure!(id == plugin.info.id, "插件记录 ID 不一致");
                        plugin.write(&tx)?;
                    }
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        tx.execute("INSERT INTO dm_catalog_meta VALUES (?)", [SCHEMA_VERSION])?;
        tx.commit()?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<(PluginInfo, String)>> {
        let mut q = self
            .conn
            .prepare(&format!("SELECT {INFO},origin FROM plugins ORDER BY id"))?;
        Ok(q.query_map([], |r| Ok((info_row(r)?, r.get(6)?)))?
            .collect::<duckdb::Result<_>>()?)
    }

    pub fn installed(&self, id: &str) -> Result<Option<Installed>> {
        let plugin = self
            .conn
            .query_row(
                &format!("SELECT {INFO},{SOURCE_COLUMNS} FROM plugins WHERE id=?"),
                [id],
                installed_row,
            )
            .optional()?;
        if let Some(item) = &plugin {
            item.validate()?;
        }
        Ok(plugin)
    }

    pub fn all_installed(&self) -> Result<Vec<Installed>> {
        let mut q = self.conn.prepare(&format!(
            "SELECT {INFO},{SOURCE_COLUMNS} FROM plugins ORDER BY id"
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
