use crate::catalog::{Catalog, GitBuild, Installed};
use crate::config::{Config, Level};
use crate::{builtin, install};
use anyhow::{Context, Result, ensure};
use semver::Version;
use std::cmp::Ordering;
use std::path::Path;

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

fn refresh(dir: &Path, plugin: &Installed, apply: bool) -> Result<String> {
    let id = &plugin.info.id;
    let source = &plugin.source;
    if source.starts_with("https://github.com/") {
        if let Some((_, rev)) = source.split_once('@') {
            return Ok(format!("固定提交 {rev}"));
        }
        let url = install::github_url(source)?;
        let revision = install::head(&url)?;
        if plugin
            .build
            .as_ref()
            .is_some_and(|b| b.revision == revision)
        {
            return Ok("已是最新提交".into());
        }
        let short = &revision[..12];
        if !apply {
            return Ok(if plugin.build.is_none() {
                format!("旧记录缺少提交号，upgrade 将从 {short} 重新编译")
            } else {
                format!("可升级到提交 {short}")
            });
        }
        let build = GitBuild {
            revision: revision.clone(),
            ..plugin.build.clone().unwrap_or_default()
        };
        let candidate = install::build_github(dir, &url, &build)?;
        candidate.publish(dir, source.clone(), Some(build), true, Some(plugin))?;
        return Ok(format!("已升级到提交 {short}"));
    }
    let candidate = install::Candidate::prepare(dir, Path::new(source))?;
    ensure!(
        candidate.info.id == *id,
        "来源文件的插件 ID 为 {}，预期为 {id}",
        candidate.info.id
    );
    let old = &plugin.info.version;
    let new = candidate.info.version.clone();
    if new == *old {
        return Ok(format!("已是最新版本 {old}"));
    }
    match version(&new)?.cmp_precedence(&version(old)?) {
        Ordering::Less => Ok(format!("已安装 {old}，来源版本 {new} 较旧")),
        Ordering::Equal => Ok(format!("已是最新版本 {old}")),
        Ordering::Greater if !apply => Ok(format!("可升级 {old} → {new}")),
        Ordering::Greater => {
            candidate.publish(dir, source.clone(), None, true, Some(plugin))?;
            Ok(format!("已升级 {old} → {new}"))
        }
    }
}

pub fn process(config: &Config, id: Option<&str>, apply: bool) -> Result<()> {
    let store = Catalog::load(&config.plugins)?;
    if let Some(id) = id {
        if builtin::find(id).is_some() {
            println!("{id} 随 dm-cli 一起更新");
            return Ok(());
        }
        ensure!(store.custom.contains_key(id), "找不到插件 {id}");
    }
    if store.custom.is_empty() {
        println!("尚未安装自定义插件");
    }
    let mut failed = 0;
    for (name, plugin) in store
        .custom
        .iter()
        .filter(|(name, _)| id.is_none_or(|id| id == name.as_str()))
    {
        match refresh(&config.plugins, plugin, apply) {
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
    Ok(())
}
