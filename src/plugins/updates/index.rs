use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, ensure};
use futures_util::{StreamExt, stream};

use crate::catalog::{self, IndexObservation, Installed, SourceIndex, SourceKind};
use crate::plugins::install;
use crate::runtime::blocking;
use crate::runtime::config::Config;
use crate::sources::{github, release};

async fn probe(plugins: &Path, plugin: &Installed, now: u64) -> Result<SourceIndex> {
    log::debug!(
        "检查插件 {} source={}",
        plugin.info.id,
        plugin.origin.kind()
    );
    let latest = match plugin.origin.kind() {
        SourceKind::Release { repo, .. } => {
            release::Release::latest_for_target(repo, release::TARGET).await?
        }
        SourceKind::GitHub { url } => github::head(&github::git_url(url)?).await?,
        SourceKind::File(path) => {
            let info = install::source_info(plugins, path).await?;
            ensure!(
                info.id == plugin.info.id || plugin.legacy_id.as_deref() == Some(&info.id),
                "来源文件的插件 ID 为 {}，预期为 {}",
                info.id,
                plugin.info.id
            );
            info.version
        }
    };
    Ok(SourceIndex {
        checked_at: now,
        latest,
    })
}

const INDEX_TTL_SECS: u64 = 24 * 60 * 60;
const MAX_CONCURRENT_PROBES: usize = 8;

fn needs_refresh(plugin: &Installed, now: u64, force: bool) -> bool {
    if plugin.origin.pinned_revision().is_some() {
        return false;
    }
    let age = plugin
        .index
        .as_ref()
        .and_then(|index| now.checked_sub(index.checked_at));
    force || age.is_none_or(|secs| secs >= INDEX_TTL_SECS)
}

// Probe without a catalog lock. Apply observations only if the stored entry still matches.
pub(super) async fn refresh(
    config: &Config,
    plugins: &[Installed],
    force: bool,
) -> Result<BTreeMap<String, Result<SourceIndex>>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let stale: Vec<_> = plugins
        .iter()
        .filter(|p| needs_refresh(p, now, force))
        .collect();
    log::debug!("来源索引需刷新 {} / {}", stale.len(), plugins.len());
    let mut observations = stream::iter(stale)
        .map(|plugin| async move { (plugin, probe(&config.plugins, plugin, now).await) })
        .buffer_unordered(MAX_CONCURRENT_PROBES);
    let mut results = BTreeMap::new();
    let mut pending = Vec::new();
    while let Some((plugin, result)) = observations.next().await {
        match result {
            Ok(index) => pending.push(IndexObservation::new(plugin, index)),
            Err(e) => {
                results.insert(plugin.info.id.clone(), Err(e));
            }
        }
    }
    if !pending.is_empty() {
        let data = config.data.clone();
        results.extend(blocking(move || catalog::merge_indices(&data, pending)).await?);
    }
    Ok(results)
}
