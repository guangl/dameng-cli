use std::collections::BTreeMap;

use anyhow::Result;
use duckdb::types::Value;
use duckdb::{Connection, OptionalExt, Row, params};

use super::{Catalog, GitBuild, Installed, PluginInfo, Source, SourceIndex, validate_id};

// These projections define the positional layout used by the row decoders below.
pub(super) const INFO: &str =
    "id, api_version, name, description, version, capabilities, local_command";
pub(super) const SOURCE_COLUMNS: &str = "source, executable, revision, package, bin, checked_at, latest, release_tag, legacy_id, legacy_data_dir";

fn info_row(r: &Row<'_>) -> duckdb::Result<PluginInfo> {
    Ok(PluginInfo {
        id: r.get(0)?,
        local_command: r.get(6)?,
        api_version: r.get(1)?,
        name: r.get(2)?,
        description: r.get(3)?,
        version: r.get(4)?,
        capabilities: toml::from_str(&r.get::<_, String>(5)?).map_err(|err| {
            duckdb::Error::FromSqlConversionFailure(5, duckdb::types::Type::Text, Box::new(err))
        })?,
    })
}

pub(super) fn installed_row(r: &Row<'_>) -> duckdb::Result<Installed> {
    let build = match r.get::<_, Option<String>>(9)? {
        Some(revision) => Some(GitBuild {
            revision,
            package: r.get(10)?,
            bin: r.get(11)?,
        }),
        None => None,
    };
    let index = match r.get::<_, Option<u64>>(12)? {
        Some(checked_at) => Some(SourceIndex {
            checked_at,
            latest: r.get(13)?,
        }),
        None => None,
    };
    let mut origin = Source {
        source: r.get(7)?,
        build,
        release_tag: r.get(14)?,
    };
    origin.normalize_git_hashes();
    Ok(Installed {
        info: info_row(r)?,
        origin,
        executable: r.get(8)?,
        legacy_id: r.get(15)?,
        legacy_data_dir: r.get(16)?,
        index,
    })
}

impl Installed {
    pub(super) fn write(&self, conn: &Connection) -> Result<()> {
        self.validate()?;
        let info = &self.info;
        let build = self.origin.build.as_ref();
        let index = self.index.as_ref();
        let mut statement = conn.prepare_cached(
            "INSERT OR REPLACE INTO plugins (
                id, api_version, name, description, version, origin, source, executable,
                revision, package, bin, checked_at, latest, release_tag, capabilities,
                legacy_id, legacy_data_dir, local_command, declared_command
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )?;
        statement.execute(params![
            info.id,
            info.api_version,
            info.name,
            info.description,
            info.version,
            self.origin.kind().as_str(),
            self.origin.source,
            self.executable,
            build.map(|b| &b.revision),
            build.and_then(|b| b.package.as_ref()),
            build.and_then(|b| b.bin.as_ref()),
            index.map(|i| i.checked_at),
            index.map(|i| &i.latest),
            self.origin.release_tag,
            toml::to_string(&info.capabilities)?,
            self.legacy_id,
            self.legacy_data_dir,
            info.local_command,
            info.capabilities.command,
        ])?;
        Ok(())
    }
}

impl Catalog {
    pub fn list(&self) -> Result<Vec<(PluginInfo, String)>> {
        let mut q = self
            .conn
            .prepare(&format!("SELECT {INFO}, origin FROM plugins ORDER BY id"))?;
        Ok(q.query_map([], |r| Ok((info_row(r)?, r.get(7)?)))?
            .collect::<duckdb::Result<_>>()?)
    }

    pub fn installed(&self, id: &str) -> Result<Option<Installed>> {
        read_install(&self.conn, "plugins", id)
    }

    pub fn installed_by_ids(&self, ids: Vec<String>) -> Result<BTreeMap<String, Installed>> {
        let ids = Value::List(ids.into_iter().map(Value::Text).collect());
        let mut query = self.conn.prepare(&format!(
            "SELECT {INFO}, {SOURCE_COLUMNS} FROM plugins WHERE id IN (SELECT unnest(?))"
        ))?;
        let mut installed = BTreeMap::new();
        for row in query.query_map([ids], installed_row)? {
            let item = row?;
            item.validate()?;
            installed.insert(item.info.id.clone(), item);
        }
        Ok(installed)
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

    pub fn previous(&self, id: &str) -> Result<Option<Installed>> {
        read_install(&self.conn, "previous_plugins", id)
    }

    pub fn restore_previous(&mut self, previous: &Installed) -> Result<()> {
        let tx = self.conn.transaction()?;
        previous.write(&tx)?;
        tx.execute(
            "DELETE FROM previous_plugins WHERE id=?",
            [&previous.info.id],
        )?;
        tx.commit()?;
        Ok(())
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
            "SELECT {INFO}, {SOURCE_COLUMNS} FROM plugins ORDER BY id"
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
            &format!("SELECT {INFO}, {SOURCE_COLUMNS} FROM {table} WHERE id=?"),
            [id],
            installed_row,
        )
        .optional()?;
    if let Some(item) = &plugin {
        item.validate()?;
    }
    Ok(plugin)
}

fn take_previous(conn: &Connection, id: &str) -> Result<Option<Installed>> {
    let previous = read_install(conn, "previous_plugins", id)?;
    conn.execute("DELETE FROM previous_plugins WHERE id=?", [id])?;
    Ok(previous)
}
