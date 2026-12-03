use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use duckdb::{Connection, params};
use serde::Deserialize;

use super::{Installed, migrate_id, model::Capabilities};

const SCHEMA_VERSION: u32 = 10;
const CREATE_HISTORY: &str = "CREATE TABLE previous_plugins AS SELECT * FROM plugins LIMIT 0";
pub(super) const LEGACY_CATALOG: &str = "catalog-v2.toml";

fn version(conn: &Connection) -> Result<Option<u32>> {
    match conn.query_row("SELECT schema_version FROM dm_catalog_meta", [], |r| {
        r.get(0)
    }) {
        Ok(value) => Ok(Some(value)),
        Err(err) => {
            let exists: bool = conn.query_row(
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

pub(super) fn is_current(conn: &Connection) -> Result<bool> {
    Ok(version(conn)? == Some(SCHEMA_VERSION))
}

pub(super) fn migrate(conn: &mut Connection, dir: &Path) -> Result<()> {
    let version = version(conn)?;
    if version == Some(SCHEMA_VERSION) {
        return Ok(());
    }
    let tx = conn.transaction()?;
    match version {
        Some(old @ 5..=9) => {
            if old < 7 {
                tx.execute_batch("ALTER TABLE plugins ADD COLUMN local_command VARCHAR")?;
            }
            if (6..=7).contains(&old) {
                tx.execute_batch("DROP TABLE command_preferences")?;
            }
            tx.execute_batch("ALTER TABLE plugins ADD COLUMN declared_command VARCHAR")?;
            tx.execute(
                "UPDATE dm_catalog_meta SET schema_version=?",
                [SCHEMA_VERSION],
            )?;
        }
        Some(1..=4) => {
            tx.execute_batch(
                "ALTER TABLE plugins RENAME TO plugins_old;
                 DROP TABLE dm_catalog_meta;",
            )?;
            create_schema(&tx)?;
            import_legacy_table(&tx)?;
        }
        None => {
            create_schema(&tx)?;
            import_legacy_file(&tx, &dir.join(LEGACY_CATALOG))?;
        }
        Some(version) => anyhow::bail!("不支持插件数据库结构版本 {version}"),
    }
    if version.is_some() {
        backfill_declared_commands(&tx, "plugins")?;
    }
    if version == Some(9) {
        tx.execute_batch("ALTER TABLE previous_plugins ADD COLUMN declared_command VARCHAR")?;
        backfill_declared_commands(&tx, "previous_plugins")?;
    } else {
        tx.execute_batch(CREATE_HISTORY)?;
    }
    tx.commit()?;
    Ok(())
}

fn backfill_declared_commands(conn: &Connection, table: &str) -> Result<()> {
    conn.execute_batch("CREATE TEMP TABLE declared_commands(id VARCHAR, command VARCHAR)")?;
    {
        let mut query = conn.prepare(&format!(
            "SELECT id, capabilities FROM {table} WHERE capabilities <> ''"
        ))?;
        let mut rows = query.query([])?;
        let mut commands = conn.appender("declared_commands")?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let capabilities: Capabilities = toml::from_str(&row.get::<_, String>(1)?)
                .with_context(|| format!("无法迁移 {table} 中 {id} 的插件元数据"))?;
            if let Some(command) = capabilities.command {
                commands.append_row(params![id, command])?;
            }
        }
        commands.flush()?;
    }
    conn.execute_batch(&format!(
        "UPDATE {table} p SET declared_command=c.command FROM declared_commands c WHERE p.id=c.id;
         DROP TABLE declared_commands"
    ))?;
    Ok(())
}

fn create_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(include_str!("../catalog.sql"))?;
    conn.execute("INSERT INTO dm_catalog_meta VALUES (?)", [SCHEMA_VERSION])?;
    Ok(())
}

fn import_legacy_table(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "INSERT INTO plugins BY NAME SELECT * FROM plugins_old WHERE origin <> 'builtin';
         DROP TABLE plugins_old;",
    )?;
    let rows = conn
        .prepare("SELECT id, source FROM plugins")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<duckdb::Result<Vec<_>>>()?;
    for (id, source) in rows {
        let scoped = migrate_id(&id, &source)?;
        if scoped != id {
            conn.execute(
                "UPDATE plugins SET id=?, legacy_id=id, legacy_data_dir=true WHERE id=?",
                params![scoped, id],
            )?;
        }
    }
    Ok(())
}

fn import_legacy_file(conn: &Connection, path: &Path) -> Result<()> {
    #[derive(Deserialize)]
    struct LegacyCatalog {
        custom: BTreeMap<String, Installed>,
    }
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    let catalog: LegacyCatalog =
        toml::from_str(&text).with_context(|| format!("无法迁移 {}", path.display()))?;
    let mut ids = BTreeSet::new();
    for (id, mut plugin) in catalog.custom {
        ensure!(id == plugin.info.id, "插件记录 ID 不一致");
        plugin.info.id = migrate_id(&id, &plugin.origin.source)?;
        plugin.legacy_data_dir = id != plugin.info.id;
        plugin.legacy_id = plugin.legacy_data_dir.then_some(id);
        ensure!(
            ids.insert(plugin.info.id.clone()),
            "迁移后插件 ID 重复：{}",
            plugin.info.id
        );
        plugin.write(conn)?;
    }
    Ok(())
}
