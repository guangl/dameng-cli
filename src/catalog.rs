use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use duckdb::{Connection, OptionalExt, Row, params};
use serde::{Deserialize, Serialize};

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

#[derive(Clone, Default, Serialize, Deserialize)]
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

#[derive(Serialize, Deserialize)]
pub struct Installed {
    pub info: PluginInfo,
    pub source: String,
    pub executable: String,
    pub build: Option<GitBuild>,
    pub index: Option<SourceIndex>,
}

pub const DATABASE: &str = "plugins.duckdb";
const INFO: &str = "id, api_version, name, description, version";
const INSTALLED: &str = "id, api_version, name, description, version, source, executable,
                         revision, package, bin, checked_at, latest";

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
    })
}

fn installed_row(r: &Row<'_>) -> duckdb::Result<Installed> {
    let build = match r.get::<_, Option<String>>(7)? {
        Some(revision) => Some(GitBuild {
            revision,
            package: r.get(8)?,
            bin: r.get(9)?,
        }),
        None => None,
    };
    let index = match r.get::<_, Option<u64>>(10)? {
        Some(checked_at) => Some(SourceIndex {
            checked_at,
            latest: r.get(11)?,
        }),
        None => None,
    };
    Ok(Installed {
        info: info_row(r)?,
        source: r.get(5)?,
        executable: r.get(6)?,
        build,
        index,
    })
}

impl Installed {
    fn validate(&self) -> Result<()> {
        self.info.validate()?;
        ensure!(builtin::find(&self.info.id).is_none(), "插件记录 ID 冲突");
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
        let build = self.build.as_ref();
        let index = self.index.as_ref();
        let origin = if self.source.starts_with("https://github.com/") {
            "github"
        } else {
            "file"
        };
        conn.prepare_cached("INSERT OR REPLACE INTO plugins
            (id,api_version,name,description,version,origin,source,executable,revision,package,bin,checked_at,latest)
            VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)")?.execute(params![info.id,info.api_version,info.name,
            info.description,info.version,origin,self.source,self.executable,
            build.map(|b| &b.revision),build.and_then(|b| b.package.as_ref()),build.and_then(|b| b.bin.as_ref()),
            index.map(|i| i.checked_at),index.map(|i| &i.latest)])?;
        Ok(())
    }
}

impl Catalog {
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
            if db.builtin_version()?.as_deref() == Some(env!("CARGO_PKG_VERSION")) {
                return Ok(db);
            }
        }
        Self::open(dir)
    }

    fn builtin_version(&self) -> Result<Option<String>> {
        let stamp = self.conn.query_row(
            "SELECT schema_version, builtin_version FROM dm_catalog_meta",
            [],
            |r| Ok((r.get::<_, u32>(0)?, r.get::<_, String>(1)?)),
        );
        match stamp {
            Ok((schema, release)) => {
                ensure!(schema == 1, "不支持插件数据库结构版本 {schema}");
                Ok(Some(release))
            }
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
        let previous = db.builtin_version()?;
        if previous.as_deref() != Some(env!("CARGO_PKG_VERSION")) {
            db.initialize(dir, previous.is_none())?;
        }
        Ok(db)
    }

    fn initialize(&mut self, dir: &Path, first_use: bool) -> Result<()> {
        let tx = self.conn.transaction()?;
        if first_use {
            tx.execute_batch(include_str!("catalog.sql"))?;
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
        tx.execute("DELETE FROM plugins WHERE origin='builtin'", [])?;
        for plugin in builtin::PLUGINS {
            let p = plugin.info();
            tx.execute(
                "INSERT INTO plugins (id,api_version,name,description,version,origin)
                      VALUES (?,?,?,?,?,'builtin')",
                params![p.id, p.api_version, p.name, p.description, p.version],
            )?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO dm_catalog_meta VALUES (1,?)",
            [env!("CARGO_PKG_VERSION")],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<(PluginInfo, String)>> {
        let mut q = self.conn.prepare(&format!(
            "SELECT {INFO},origin FROM plugins ORDER BY origin <> 'builtin',id"
        ))?;
        Ok(q.query_map([], |r| Ok((info_row(r)?, r.get(5)?)))?
            .collect::<duckdb::Result<_>>()?)
    }

    pub fn show(&self, id: &str) -> Result<(PluginInfo, Option<String>)> {
        self.conn
            .query_row(
                &format!("SELECT {INFO},source FROM plugins WHERE id=?"),
                [id],
                |r| Ok((info_row(r)?, r.get(5)?)),
            )
            .optional()?
            .with_context(|| format!("找不到插件 {id}"))
    }

    pub fn installed(&self, id: &str) -> Result<Option<Installed>> {
        let plugin = self
            .conn
            .query_row(
                &format!("SELECT {INSTALLED} FROM plugins WHERE id=? AND origin<>'builtin'"),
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
            "SELECT {INSTALLED} FROM plugins WHERE origin<>'builtin' ORDER BY id"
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

pub fn bin_dir(dir: &Path) -> PathBuf {
    dir.join("bin")
}
