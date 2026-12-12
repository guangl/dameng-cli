mod changes;
mod indices;
mod model;
mod records;
mod schema;
mod selectors;

use std::fs::{self, File};
use std::path::Path;

use anyhow::{Context, Result};
use duckdb::{AccessMode, Connection};

pub use changes::Change;
pub use indices::{IndexObservation, merge_indices};
pub use model::{
    GitBuild, Installed, PluginInfo, Source, SourceIndex, SourceKind, migrate_id, validate_id,
};
pub use selectors::{is_builtin, validate_local_command};

pub const DATABASE: &str = "plugins.duckdb";
const LOCK_FILE: &str = "catalog.lock";

pub struct Catalog {
    // Drop the database handle before releasing the cross-process lock.
    conn: Connection,
    _lock: File,
}

impl Catalog {
    // Keep the transaction boundary inside the catalog. Any error drops the
    // transaction before the writer releases the process lock.
    pub fn transaction(&self, work: impl FnOnce(&Self) -> Result<()>) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        work(self)?;
        tx.commit()?;
        Ok(())
    }

    pub async fn lookup(data: &Path, id: &str) -> Result<Option<Installed>> {
        let data = data.to_owned();
        let id = id.to_owned();
        crate::runtime::blocking(move || Self::read(&data)?.installed(&id)).await
    }

    fn connect(dir: &Path, lock: File, mode: AccessMode) -> Result<Self> {
        let config = duckdb::Config::default().threads(1)?.access_mode(mode)?;
        let path = dir.join(DATABASE);
        let conn = Connection::open_with_flags(&path, config)
            .with_context(|| format!("无法打开 {}", path.display()))?;
        Ok(Self { conn, _lock: lock })
    }

    // Tab completion must never create or migrate a catalog, or wait for a writer.
    pub fn for_completion(dir: &Path) -> Result<Self> {
        let lock = File::open(dir.join(LOCK_FILE))?;
        lock.try_lock_shared()?;
        Self::connect(dir, lock, AccessMode::ReadOnly)
    }

    pub fn list_if_present(dir: &Path) -> Result<Vec<(PluginInfo, String)>> {
        if dir.join(DATABASE).try_exists()? || dir.join(schema::LEGACY_CATALOG).try_exists()? {
            return Self::read(dir)?.list();
        }
        Ok(Vec::new())
    }

    // Existing catalogs can be queried alongside other read-only DuckDB clients.
    pub fn read(dir: &Path) -> Result<Self> {
        if dir.join(DATABASE).try_exists()? {
            let lock = lock_file(dir)?;
            lock.lock_shared()?;
            let db = Self::connect(dir, lock, AccessMode::ReadOnly)?;
            if schema::is_current(&db.conn)? {
                return Ok(db);
            }
        }
        Self::open(dir)
    }

    pub fn open(dir: &Path) -> Result<Self> {
        let lock = lock_file(dir)?;
        lock.lock()?;
        let mut db = Self::connect(dir, lock, AccessMode::Automatic)?;
        schema::migrate(&mut db.conn, dir)?;
        Ok(db)
    }
}

fn lock_file(dir: &Path) -> Result<File> {
    fs::create_dir_all(dir)?;
    Ok(File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(LOCK_FILE))?)
}
