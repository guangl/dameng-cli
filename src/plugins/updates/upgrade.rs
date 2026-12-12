use std::cmp::Ordering;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use semver::Version;

use crate::catalog::{GitBuild, Installed, Source, SourceIndex, SourceKind};
use crate::plugins::install;
use crate::runtime::config::Config;
use crate::sources::{github, release};

use super::Operation;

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

pub(super) enum Outcome {
    Detail(String),
    Current(String),
    Pinned(String),
    Ahead(String),
}

pub(super) async fn process_plugin(
    config: &Config,
    plugin: &Installed,
    operation: Operation,
    refreshed: Option<Result<SourceIndex>>,
) -> Result<Outcome> {
    if let Some(rev) = plugin.origin.pinned_revision() {
        ensure!(
            !rev.trim().is_empty(),
            "Git 固定提交不能为空，请重新安装插件"
        );
        return Ok(Outcome::Pinned(format!("固定提交 {rev}")));
    }
    let refreshed = refreshed.transpose()?;
    let latest = &refreshed
        .as_ref()
        .or(plugin.index.as_ref())
        .context("缺少插件索引")?
        .latest;
    let apply = matches!(operation, Operation::Upgrade { dry_run: false });

    match plugin.origin.kind() {
        SourceKind::Release { repo, tag } => {
            upgrade_release(config, plugin, repo, tag, latest, apply).await
        }
        SourceKind::GitHub { url } => upgrade_git(config, plugin, url, latest, apply).await,
        SourceKind::File(path) => upgrade_file(config, plugin, path, latest, apply).await,
    }
}

async fn upgrade_release(
    config: &Config,
    plugin: &Installed,
    repo: &str,
    tag: &str,
    latest: &str,
    apply: bool,
) -> Result<Outcome> {
    if latest == tag {
        return Ok(Outcome::Current(format!("已是最新 Release {tag}")));
    }
    if !apply {
        return Ok(Outcome::Detail(format!("可升级 Release {tag} → {latest}")));
    }
    let (candidate, origin) = release::prepare(&config.plugins, repo, Some(latest), None).await?;
    candidate
        .publish(config, origin, install::Publish::Upgrade(plugin.clone()))
        .await?;
    Ok(Outcome::Detail(format!("已升级 Release {tag} → {latest}")))
}

async fn upgrade_git(
    config: &Config,
    plugin: &Installed,
    url: &str,
    latest: &str,
    apply: bool,
) -> Result<Outcome> {
    ensure!(
        matches!(latest.len(), 40 | 64) && latest.bytes().all(|c| c.is_ascii_hexdigit()),
        "索引提交无效，请重新运行 dm update"
    );
    if plugin
        .origin
        .build
        .as_ref()
        .is_some_and(|b| b.revision.eq_ignore_ascii_case(latest))
    {
        return Ok(Outcome::Current("已是最新提交".into()));
    }
    let short = &latest[..12];
    if !apply {
        return Ok(Outcome::Detail(format!("可升级到提交 {short}")));
    }
    let build = GitBuild {
        revision: latest.to_owned(),
        ..plugin.origin.build.clone().unwrap_or_default()
    };
    let url = github::git_url(url)?;
    let candidate = github::build(&config.plugins, &url, &build).await?;
    let origin = Source {
        build: Some(build),
        ..plugin.origin.clone()
    };
    candidate
        .publish(config, origin, install::Publish::Upgrade(plugin.clone()))
        .await?;
    Ok(Outcome::Detail(format!("已升级到提交 {short}")))
}

async fn upgrade_file(
    config: &Config,
    plugin: &Installed,
    path: &Path,
    latest: &str,
    apply: bool,
) -> Result<Outcome> {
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
            let candidate = install::Candidate::prepare(&config.plugins, path).await?;
            ensure!(
                candidate.info.version == latest,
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
