mod api;
mod archive;

use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use crate::catalog::Source;
use crate::plugins::install::Candidate;
use crate::runtime::checksum;
use crate::sources::github;

pub use api::{lookup, validate_tag};

pub const TARGET: &str = env!("DM_TARGET");

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    digest: Option<String>,
}

#[derive(Deserialize)]
pub struct Release {
    pub tag_name: String,
    assets: Vec<Asset>,
}

impl Release {
    pub fn into_source(self, repo: &str) -> Result<Source> {
        Ok(Source {
            source: github::git_url(repo)?.trim_end_matches(".git").into(),
            build: None,
            release_tag: Some(self.tag_name),
        })
    }

    fn asset<'t>(&self, requested: &'t str) -> Result<(&Asset, &'t str)> {
        if let Some(asset) = self.exact_asset(requested)? {
            return Ok((asset, requested));
        }
        const ARM64_MUSL: &str = "aarch64-unknown-linux-musl";
        if requested == "aarch64-unknown-linux-gnu"
            && let Some(asset) = self.exact_asset(ARM64_MUSL)?
        {
            return Ok((asset, ARM64_MUSL));
        }
        bail!("{} 没有 {requested} 的插件程序", self.tag_name)
    }

    fn exact_asset(&self, target: &str) -> Result<Option<&Asset>> {
        let suffix = format!("-{target}");
        let raw = format!("{suffix}{}", executable_suffix(target));
        let tar = format!("{suffix}.tar.gz");
        let zip = format!("{suffix}.zip");
        let mut candidates = self.assets.iter().filter(|a| {
            [&raw, &tar, &zip]
                .iter()
                .any(|suffix| a.name.ends_with(suffix.as_str()))
        });
        let asset = candidates.next();
        ensure!(
            candidates.next().is_none(),
            "Release 有多个匹配 {target} 的程序"
        );
        Ok(asset)
    }

    pub async fn latest_for_target(repo: &str, target: &str) -> Result<String> {
        let release = lookup(repo, None).await?;
        release.asset(target)?;
        Ok(release.tag_name)
    }

    pub async fn download(&self, repo: &str, target: &str, path: &Path) -> Result<()> {
        let (asset, asset_target) = self.asset(target)?;
        self.download_asset(repo, asset_target, asset, path).await
    }

    pub async fn download_manager(&self, repo: &str, target: &str, path: &Path) -> Result<()> {
        // The manager compares its build target to the manifest during offline install.
        let asset = self.exact_asset(target)?.with_context(|| {
            format!(
                "{} 缺少 {target} 管理器，可用 --manager 提供目标平台程序",
                self.tag_name
            )
        })?;
        self.download_asset(repo, target, asset, path).await
    }

    async fn download_asset(
        &self,
        repo: &str,
        asset_target: &str,
        asset: &Asset,
        path: &Path,
    ) -> Result<()> {
        let sums = self.assets.iter().find(|a| a.name == "SHA256SUMS");
        let downloaded = asset.fetch_verified(repo, sums).await?;
        archive::write_program(
            downloaded.path(),
            path,
            &asset.name,
            asset_target,
            &self.tag_name,
        )
        .await
    }
}

impl Asset {
    async fn fetch_verified(
        &self,
        repo: &str,
        sums: Option<&Asset>,
    ) -> Result<tempfile::NamedTempFile> {
        let api_hash = self
            .digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"));
        ensure!(
            api_hash.is_some() || sums.is_some(),
            "Release 缺少 SHA-256 校验信息"
        );
        let file = self.fetch(repo).await?;
        let actual = checksum::hash_file(file.path()).await?;
        if let Some(hash) = api_hash {
            ensure!(
                actual.eq_ignore_ascii_case(hash),
                "{} 的 SHA-256 校验失败",
                self.name
            );
        }
        if let Some(sums) = sums {
            let sums = sums.fetch(repo).await?;
            let text = tokio::fs::read_to_string(sums.path()).await?;
            self.verify_checksum_entry(&text, &actual)?;
        }
        Ok(file)
    }

    fn verify_checksum_entry(&self, sums: &str, actual: &str) -> Result<()> {
        let mut matches = sums.lines().filter_map(|line| {
            let (hash, name) = line.split_once(char::is_whitespace)?;
            (name.trim_start().trim_start_matches('*') == self.name).then_some(hash)
        });
        match (matches.next(), matches.next()) {
            (Some(hash), None) if hash.eq_ignore_ascii_case(actual) => Ok(()),
            _ => bail!("SHA256SUMS 中 {} 的记录缺失、重复或不匹配", self.name),
        }
    }
}

fn executable_suffix(target: &str) -> &'static str {
    if target.contains("windows") {
        ".exe"
    } else {
        ""
    }
}

pub async fn prepare(
    plugins: &Path,
    repo: &str,
    tag: Option<&str>,
    snapshot_hash: Option<&str>,
) -> Result<(Candidate, Source)> {
    let release = lookup(repo, tag).await?;
    let tmp = tempfile::NamedTempFile::new()?;
    release.download(repo, TARGET, tmp.path()).await?;
    let candidate = Candidate::prepare_checked(plugins, tmp.path(), snapshot_hash).await?;
    Ok((candidate, release.into_source(repo)?))
}
