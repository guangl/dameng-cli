use crate::catalog::{self, Catalog, GitBuild, Installed, SourceIndex};
use crate::config::{Config, Level};
use crate::{builtin, install};
use anyhow::{Context, Result, ensure};
use semver::Version;
use std::cmp::Ordering;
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

fn source_index(dir: &Path, plugin: &Installed, force: bool) -> Result<SourceIndex> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    if !force
        && let Some(index) = &plugin.index
        && now
            .checked_sub(index.checked_at)
            .is_some_and(|age| age < 24 * 60 * 60)
    {
        return Ok(index.clone());
    }
    let latest = if plugin.source.starts_with("https://github.com/") {
        install::head(&install::github_url(&plugin.source)?)?
    } else {
        let candidate = install::Candidate::prepare(dir, Path::new(&plugin.source))?;
        ensure!(
            candidate.info.id == plugin.info.id,
            "来源文件的插件 ID 为 {}，预期为 {}",
            candidate.info.id,
            plugin.info.id
        );
        candidate.info.version
    };
    let index = SourceIndex {
        checked_at: now,
        latest,
    };
    let _lock = catalog::lock(dir)?;
    let mut catalog = Catalog::load(dir)?;
    let entry = catalog
        .custom
        .get_mut(&plugin.info.id)
        .filter(|p| p.executable == plugin.executable)
        .context("插件已被其他进程修改，请重试")?;
    // A concurrent refresh may already have published a newer observation.
    if entry.index != plugin.index
        && let Some(saved) = &entry.index
    {
        return Ok(saved.clone());
    }
    entry.index = Some(index.clone());
    catalog.save(dir)?;
    Ok(index)
}

fn process_plugin(dir: &Path, plugin: &Installed, operation: Operation) -> Result<String> {
    let source = &plugin.source;
    let github = source.starts_with("https://github.com/");
    if github && let Some((_, rev)) = source.split_once('@') {
        return Ok(format!("固定提交 {rev}"));
    }
    let index = source_index(dir, plugin, matches!(operation, Operation::Update))?;
    let latest = index.latest;
    let apply = matches!(operation, Operation::Upgrade { dry_run: false });
    if github {
        ensure!(
            matches!(latest.len(), 40 | 64) && latest.bytes().all(|c| c.is_ascii_hexdigit()),
            "索引提交无效，请重新运行 dm-cli update"
        );
        if plugin.build.as_ref().is_some_and(|b| b.revision == latest) {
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
    if &latest == old {
        return Ok(format!("已是最新版本 {old}"));
    }
    match version(&latest)?.cmp_precedence(&version(old)?) {
        Ordering::Less => Ok(format!("已安装 {old}，来源版本 {latest} 较旧")),
        Ordering::Equal => Ok(format!("已是最新版本 {old}")),
        Ordering::Greater if !apply => Ok(format!("可升级 {old} → {latest}")),
        Ordering::Greater => {
            let candidate = install::Candidate::prepare(dir, Path::new(source))?;
            ensure!(
                candidate.info.version == latest,
                "来源文件的版本已变化，请重新运行 dm-cli update"
            );
            candidate.publish(dir, source.clone(), None, true, Some(plugin))?;
            Ok(format!("已升级 {old} → {latest}"))
        }
    }
}

pub fn process(config: &Config, ids: &[String], operation: Operation) -> Result<()> {
    let store = Catalog::load(&config.plugins)?;
    for id in ids {
        store.info(id)?;
        if builtin::find(id).is_some() {
            println!("{id} 随 dm-cli 一起更新");
        }
    }
    let mut failed = 0;
    for (name, plugin) in &store.custom {
        if !ids.is_empty() && !ids.contains(name) {
            continue;
        }
        match process_plugin(&config.plugins, plugin, operation) {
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
        Operation::Upgrade { .. } if store.custom.is_empty() && ids.is_empty() => {
            println!("没有需要升级的插件")
        }
        _ => {}
    }
    Ok(())
}
