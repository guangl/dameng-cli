use crate::catalog::{Catalog, GitBuild, Installed, SourceIndex};
use crate::config::{Config, Level};
use crate::{builtin, install};
use anyhow::{Context, Result, ensure};
use duckdb::params;
use semver::Version;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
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
        .source
        .strip_prefix("https://github.com/")?
        .split_once('@')
        .map(|(_, rev)| rev)
}

fn probe(dir: &Path, plugin: &Installed, now: u64) -> Result<SourceIndex> {
    let latest = if plugin.source.starts_with("https://github.com/") {
        install::head(&install::github_url(&plugin.source)?)?
    } else {
        let info = install::source_info(dir, Path::new(&plugin.source))?;
        ensure!(
            info.id == plugin.info.id,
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

// Only stale entries require a worker. Keep registry locks out of source probes,
// then merge the observations once, checking for replacements and concurrent refreshes.
fn refresh_indices<'a>(
    dir: &Path,
    plugins: &[&'a Installed],
    force: bool,
) -> Result<BTreeMap<&'a str, Result<SourceIndex>>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let stale: Vec<_> = plugins
        .iter()
        .copied()
        .filter(|p| {
            pinned(p).is_none()
                && (force
                    || !p.index.as_ref().is_some_and(|idx| {
                        now.checked_sub(idx.checked_at)
                            .is_some_and(|age| age < 24 * 60 * 60)
                    }))
        })
        .collect();
    if stale.is_empty() {
        return Ok(BTreeMap::new());
    }

    let observe = |group: &[&'a Installed]| {
        group
            .iter()
            .map(|&p| (p, probe(dir, p, now)))
            .collect::<Vec<_>>()
    };
    let observations = if stale.len() == 1 {
        observe(&stale)
    } else {
        // Bound simultaneous child processes and network requests even on large hosts.
        std::thread::scope(|scope| {
            let workers: Vec<_> = stale
                .chunks(stale.len().div_ceil(8))
                .map(|group| scope.spawn(move || observe(group)))
                .collect();
            workers
                .into_iter()
                .flat_map(|worker| worker.join().expect("plugin metadata worker panicked"))
                .collect()
        })
    };
    let mut results = BTreeMap::new();
    let mut pending = Vec::new();
    for (plugin, result) in observations {
        match result {
            Ok(index) => pending.push((plugin, index)),
            Err(e) => {
                results.insert(plugin.info.id.as_str(), Err(e));
            }
        }
    }
    if !pending.is_empty() {
        let mut db = Catalog::open(dir)?;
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
        for (p, _) in pending {
            let id = p.info.id.as_str();
            results.insert(id, saved.remove(id).context("插件已被其他进程修改，请重试"));
        }
    }
    Ok(results)
}

fn process_plugin(
    dir: &Path,
    plugin: &Installed,
    operation: Operation,
    refreshed: Option<Result<SourceIndex>>,
) -> Result<String> {
    let source = &plugin.source;
    let github = source.starts_with("https://github.com/");
    if let Some(rev) = pinned(plugin) {
        return Ok(format!("固定提交 {rev}"));
    }
    let refreshed = refreshed.transpose()?;
    let index = refreshed
        .as_ref()
        .or(plugin.index.as_ref())
        .context("缺少插件索引")?;
    let latest = &index.latest;
    let apply = matches!(operation, Operation::Upgrade { dry_run: false });
    if github {
        ensure!(
            matches!(latest.len(), 40 | 64) && latest.bytes().all(|c| c.is_ascii_hexdigit()),
            "索引提交无效，请重新运行 dm-cli update"
        );
        if plugin.build.as_ref().is_some_and(|b| &b.revision == latest) {
            return Ok("已是最新提交".into());
        }
        let short = &latest[..12];
        if !apply {
            return Ok(format!("可升级到提交 {short}"));
        }
        let build = GitBuild {
            revision: latest.clone(),
            ..plugin.build.clone().unwrap_or_default()
        };
        let candidate = install::build_github(dir, &install::github_url(source)?, &build)?;
        candidate.publish(dir, source.clone(), Some(build), true, Some(plugin))?;
        return Ok(format!("已升级到提交 {short}"));
    }

    let old = &plugin.info.version;
    if latest == old {
        return Ok(format!("已是最新版本 {old}"));
    }
    match version(latest)?.cmp_precedence(&version(old)?) {
        Ordering::Less => Ok(format!("已安装 {old}，来源版本 {latest} 较旧")),
        Ordering::Equal => Ok(format!("已是最新版本 {old}")),
        Ordering::Greater if !apply => Ok(format!("可升级 {old} → {latest}")),
        Ordering::Greater => {
            let candidate = install::Candidate::prepare(dir, Path::new(source))?;
            ensure!(
                &candidate.info.version == latest,
                "来源文件的版本已变化，请重新运行 dm-cli update"
            );
            candidate.publish(dir, source.clone(), None, true, Some(plugin))?;
            Ok(format!("已升级 {old} → {latest}"))
        }
    }
}

pub fn process(config: &Config, ids: &[String], operation: Operation) -> Result<()> {
    let selected = {
        let db = Catalog::read(&config.plugins)?;
        if ids.is_empty() {
            db.all_installed()?
        } else {
            let mut selected = Vec::new();
            for id in ids.iter().collect::<BTreeSet<_>>() {
                if builtin::find(id).is_some() {
                    println!("{id} 随 dm-cli 一起更新");
                } else {
                    selected.push(
                        db.installed(id)?
                            .with_context(|| format!("找不到插件 {id}"))?,
                    );
                }
            }
            selected
        }
    };
    let plugins: Vec<_> = selected.iter().collect();
    let mut refreshed = refresh_indices(
        &config.plugins,
        &plugins,
        matches!(operation, Operation::Update),
    )?;
    let mut failed = 0;
    for plugin in plugins {
        let name = &plugin.info.id;
        match process_plugin(
            &config.plugins,
            plugin,
            operation,
            refreshed.remove(name.as_str()),
        ) {
            Ok(result) => {
                println!("{name}  {result}");
                config.record(Level::Info, &format!("{name} {result}"));
            }
            Err(e) => {
                failed += 1;
                eprintln!("{name}  {e:#}");
                config.record(Level::Error, &format!("{name} {e:#}"));
            }
        }
    }
    ensure!(failed == 0, "{failed} 个插件处理失败");
    match operation {
        Operation::Update => println!("已刷新插件索引"),
        Operation::Upgrade { .. } if selected.is_empty() && ids.is_empty() => {
            println!("没有需要升级的插件")
        }
        _ => {}
    }
    Ok(())
}
