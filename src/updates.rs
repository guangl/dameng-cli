use crate::blocking;
use crate::catalog::{Catalog, GitBuild, Installed, SourceIndex};
use crate::config::Config;
use crate::diagnostics::outln;
use crate::{install, release};
use anyhow::{Context, Result, ensure};
use duckdb::params;
use futures_util::{StreamExt, stream};
use semver::Version;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

fn version(text: &str) -> Result<Version> {
    // Older plugins commonly use 1 or 1.2 instead of the three-part SemVer spelling.
    let mut text = text.to_owned();
    if text
        .split('.')
        .all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
    {
        while text.matches('.').count() < 2 {
            text.push_str(".0");
        }
    }
    Version::parse(&text).context("无法比较版本号，请用 install --replace 明确替换")
}

#[derive(Clone, Copy)]
pub enum Operation {
    Update,
    Upgrade { dry_run: bool },
}

fn pinned(plugin: &Installed) -> Option<&str> {
    plugin
        .origin
        .source
        .strip_prefix("https://github.com/")?
        .split_once('@')
        .map(|(_, rev)| rev)
}

async fn probe(plugins: &Path, plugin: &Installed, now: u64) -> Result<SourceIndex> {
    log::debug!(
        "检查插件 {} source={}",
        plugin.info.id,
        plugin.origin.kind()
    );
    let latest = if plugin.origin.release_tag.is_some() {
        release::Release::latest_for_target(&plugin.origin.source, release::TARGET).await?
    } else if plugin.origin.source.starts_with("https://github.com/") {
        install::head(&install::github_url(&plugin.origin.source)?).await?
    } else {
        let info = install::source_info(plugins, Path::new(&plugin.origin.source)).await?;
        ensure!(
            info.id == plugin.info.id || plugin.legacy_id.as_deref() == Some(&info.id),
            "来源文件的插件 ID 为 {}，预期为 {}",
            info.id,
            plugin.info.id
        );
        info.version
    };
    Ok(SourceIndex {
        checked_at: now,
        latest,
    })
}

// Probe without a catalog lock. Apply observations only if the stored entry still matches.
async fn refresh_indices(
    config: &Config,
    plugins: &[Installed],
    force: bool,
) -> Result<BTreeMap<String, Result<SourceIndex>>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let stale: Vec<_> = plugins
        .iter()
        .filter(|p| {
            pinned(p).is_none()
                && (force
                    || !p.index.as_ref().is_some_and(|idx| {
                        now.checked_sub(idx.checked_at)
                            .is_some_and(|age| age < 24 * 60 * 60)
                    }))
        })
        .collect();
    log::debug!("来源索引需刷新 {} / {}", stale.len(), plugins.len());
    let mut observations = stream::iter(stale)
        .map(|plugin| async move { (plugin, probe(&config.plugins, plugin, now).await) })
        .buffer_unordered(8);
    let mut results = BTreeMap::new();
    let mut pending = Vec::new();
    while let Some((plugin, result)) = observations.next().await {
        match result {
            Ok(index) => pending.push((plugin.clone(), index)),
            Err(e) => {
                results.insert(plugin.info.id.clone(), Err(e));
            }
        }
    }
    if !pending.is_empty() {
        let data = config.data.clone();
        results.extend(blocking(move || merge_indices(&data, pending)).await?);
    }
    Ok(results)
}

fn merge_indices(
    data: &Path,
    pending: Vec<(Installed, SourceIndex)>,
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
        for (p, index) in &pending {
            let previous = p.index.as_ref();
            rows.append_row(params![
                p.info.id,
                p.executable,
                previous.map(|i| i.checked_at),
                previous.map(|i| &i.latest),
                index.checked_at,
                index.latest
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
        .map(|(p, _)| {
            let id = p.info.id;
            let index = saved.remove(&id).context("插件已被其他进程修改，请重试");
            (id, index)
        })
        .collect())
}

enum Outcome {
    Detail(String),
    Current(String),
    Pinned(String),
    Ahead(String),
}

async fn process_plugin(
    config: &Config,
    plugin: &Installed,
    operation: Operation,
    refreshed: Option<Result<SourceIndex>>,
) -> Result<Outcome> {
    let source = &plugin.origin.source;
    let github = source.starts_with("https://github.com/");
    if let Some(rev) = pinned(plugin) {
        return Ok(Outcome::Pinned(format!("固定提交 {rev}")));
    }
    let refreshed = refreshed.transpose()?;
    let index = refreshed
        .as_ref()
        .or(plugin.index.as_ref())
        .context("缺少插件索引")?;
    let latest = &index.latest;
    let apply = matches!(operation, Operation::Upgrade { dry_run: false });
    if let Some(tag) = &plugin.origin.release_tag {
        if latest == tag {
            return Ok(Outcome::Current(format!("已是最新 Release {tag}")));
        }
        if !apply {
            return Ok(Outcome::Detail(format!("可升级 Release {tag} → {latest}")));
        }
        let (candidate, origin) =
            release::prepare(&config.plugins, source, Some(latest), None).await?;
        candidate
            .publish(config, origin, install::Publish::Upgrade(plugin.clone()))
            .await?;
        return Ok(Outcome::Detail(format!("已升级 Release {tag} → {latest}")));
    }
    if github {
        ensure!(
            matches!(latest.len(), 40 | 64) && latest.bytes().all(|c| c.is_ascii_hexdigit()),
            "索引提交无效，请重新运行 dm update"
        );
        if plugin
            .origin
            .build
            .as_ref()
            .is_some_and(|b| &b.revision == latest)
        {
            return Ok(Outcome::Current("已是最新提交".into()));
        }
        let short = &latest[..12];
        if !apply {
            return Ok(Outcome::Detail(format!("可升级到提交 {short}")));
        }
        let build = GitBuild {
            revision: latest.clone(),
            ..plugin.origin.build.clone().unwrap_or_default()
        };
        let candidate =
            install::build_github(&config.plugins, &install::github_url(source)?, &build).await?;
        candidate
            .publish(
                config,
                crate::catalog::Source {
                    build: Some(build),
                    ..plugin.origin.clone()
                },
                install::Publish::Upgrade(plugin.clone()),
            )
            .await?;
        return Ok(Outcome::Detail(format!("已升级到提交 {short}")));
    }

    let old = &plugin.info.version;
    if latest == old {
        return Ok(Outcome::Current(format!("已是最新版本 {old}")));
    }
    match version(latest)?.cmp_precedence(&version(old)?) {
        Ordering::Less => Ok(Outcome::Ahead(format!(
            "已安装 {old}，来源版本 {latest} 较旧"
        ))),
        Ordering::Equal => Ok(Outcome::Current(format!("已是最新版本 {old}"))),
        Ordering::Greater if !apply => Ok(Outcome::Detail(format!("可升级 {old} → {latest}"))),
        Ordering::Greater => {
            let candidate = install::Candidate::prepare(&config.plugins, Path::new(source)).await?;
            ensure!(
                &candidate.info.version == latest,
                "来源文件的版本已变化，请重新运行 dm update"
            );
            candidate
                .publish(
                    config,
                    plugin.origin.clone(),
                    install::Publish::Upgrade(plugin.clone()),
                )
                .await?;
            Ok(Outcome::Detail(format!("已升级 {old} → {latest}")))
        }
    }
}

pub async fn process(config: &Config, ids: Vec<String>, operation: Operation) -> Result<()> {
    let data = config.data.clone();
    let summarize = ids.is_empty() && matches!(operation, Operation::Upgrade { dry_run: true });
    let selected = blocking(move || {
        let db = Catalog::read(&data)?;
        if ids.is_empty() {
            db.all_installed()
        } else {
            let mut selected = BTreeMap::new();
            for selector in ids {
                let plugin = db.select_installed(&selector)?;
                selected.insert(plugin.info.id.clone(), plugin);
            }
            Ok(selected.into_values().collect())
        }
    })
    .await?;
    let mut refreshed =
        refresh_indices(config, &selected, matches!(operation, Operation::Update)).await?;
    let mut failed = 0;
    let (mut current, mut pinned, mut ahead) = (0, 0, 0);
    for plugin in &selected {
        let name = &plugin.info.id;
        match process_plugin(config, plugin, operation, refreshed.remove(name.as_str())).await {
            Ok(result) => {
                let (message, count) = match result {
                    Outcome::Detail(message) => (message, None),
                    Outcome::Current(message) => (message, Some(&mut current)),
                    Outcome::Pinned(message) => (message, Some(&mut pinned)),
                    Outcome::Ahead(message) => (message, Some(&mut ahead)),
                };
                if let Some(count) = count.filter(|_| summarize) {
                    *count += 1;
                } else {
                    outln!("{name}  {message}")?;
                }
                log::info!("{name} {message}");
            }
            Err(e) => {
                failed += 1;
                let message = crate::diagnostics::describe(&e);
                log::error!("{name} {message}");
                crate::diagnostics::stderr(format_args!("{name}  {message}"));
            }
        }
    }
    let summary: Vec<_> = [
        (current, "已是最新"),
        (pinned, "固定提交"),
        (ahead, "高于来源版本"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, status)| format!("{count} 个{status}"))
    .collect();
    if !summary.is_empty() {
        outln!("{}", summary.join("，"))?;
    }
    ensure!(failed == 0, "{failed} 个插件处理失败");
    match operation {
        Operation::Update => outln!("已刷新插件索引")?,
        Operation::Upgrade { .. } if selected.is_empty() => outln!("没有需要升级的插件")?,
        _ => {}
    }
    Ok(())
}
