use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result};
use duckdb::params;

use super::{Catalog, Installed, SourceIndex};

/// Snapshot the fields used for the compare-and-swap after a source probe.
pub struct IndexObservation {
    id: String,
    executable: String,
    previous: Option<SourceIndex>,
    observed: SourceIndex,
}

impl IndexObservation {
    pub fn new(plugin: &Installed, observed: SourceIndex) -> Self {
        Self {
            id: plugin.info.id.clone(),
            executable: plugin.executable.clone(),
            previous: plugin.index.clone(),
            observed,
        }
    }
}

pub fn merge_indices(
    data: &Path,
    pending: Vec<IndexObservation>,
) -> Result<BTreeMap<String, Result<SourceIndex>>> {
    let mut db = Catalog::open(data)?;
    let tx = db.conn.transaction()?;
    tx.execute_batch(
        "CREATE TEMP TABLE observations (
            id VARCHAR, executable VARCHAR, prev_time UBIGINT, prev_latest VARCHAR,
            new_time UBIGINT, new_latest VARCHAR)",
    )?;
    {
        let mut rows = tx.appender("observations")?;
        for observation in &pending {
            let previous = observation.previous.as_ref();
            rows.append_row(params![
                observation.id,
                observation.executable,
                previous.map(|i| i.checked_at),
                previous.map(|i| &i.latest),
                observation.observed.checked_at,
                observation.observed.latest
            ])?;
        }
        rows.flush()?;
    }
    tx.execute_batch("UPDATE plugins p SET checked_at=o.new_time, latest=o.new_latest
            FROM observations o WHERE p.id=o.id AND p.executable=o.executable
            AND p.checked_at IS NOT DISTINCT FROM o.prev_time
            AND p.latest IS NOT DISTINCT FROM o.prev_latest
            AND (p.checked_at IS DISTINCT FROM o.new_time OR p.latest IS DISTINCT FROM o.new_latest)")?;
    let mut saved: BTreeMap<String, SourceIndex> = {
        let mut q = tx.prepare(
            "SELECT p.id, p.checked_at, p.latest FROM plugins p
                JOIN observations o ON p.id=o.id AND p.executable=o.executable
                WHERE p.checked_at IS NOT NULL",
        )?;
        q.query_map([], |r| {
            Ok((
                r.get(0)?,
                SourceIndex {
                    checked_at: r.get(1)?,
                    latest: r.get(2)?,
                },
            ))
        })?
        .collect::<duckdb::Result<_>>()?
    };
    tx.commit()?;
    Ok(pending
        .into_iter()
        .map(|observation| {
            let id = observation.id;
            let index = saved.remove(&id).context("插件已被其他进程修改，请重试");
            (id, index)
        })
        .collect())
}
