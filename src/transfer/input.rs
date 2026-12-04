use std::path::Path;

use anyhow::{Context, Result};

use super::manifest::Entry;
use crate::catalog::{Installed, Source, SourceKind};
use crate::plugins::install::Candidate;
use crate::runtime::checksum;
use crate::runtime::config::Config;
use crate::sources::{github, release};

pub enum RestoreInput<'a> {
    Bundle(&'a Path),
    Manifest {
        path: &'a Path,
        files: Option<&'a Path>,
    },
}

impl RestoreInput<'_> {
    pub(super) async fn matches_installed(
        &self,
        config: &Config,
        entry: &Entry,
        old: &Installed,
        same_target: bool,
    ) -> Result<bool> {
        let origin = &entry.origin;
        let binary = config.plugins.join(&old.executable);
        if old.origin != *origin || !entry.matches_version(&old.info.version) || !binary.is_file() {
            return Ok(false);
        }
        if matches!(self, Self::Manifest { files: Some(_), .. })
            && matches!(origin.kind(), SourceKind::File(_))
        {
            return Ok(false);
        }
        if !same_target
            || (matches!(self, Self::Manifest { .. })
                && matches!(origin.kind(), SourceKind::GitHub { .. })
                && origin.build.is_some())
        {
            return Ok(true);
        }
        Ok(checksum::hash_file(&binary)
            .await?
            .eq_ignore_ascii_case(&entry.sha256))
    }

    pub(super) async fn prepare(
        &self,
        config: &Config,
        entry: &Entry,
        relative_path: &str,
        same_target: bool,
    ) -> Result<(Candidate, Source)> {
        let files = match self {
            Self::Bundle(bundle) => {
                let binary = bundle.join("plugins").join(relative_path);
                let candidate =
                    Candidate::prepare_checked(&config.plugins, &binary, Some(&entry.sha256))
                        .await?;
                return Ok((candidate, entry.origin.clone()));
            }
            Self::Manifest { files, .. } => files,
        };
        let expected_hash = same_target.then_some(entry.sha256.as_str());
        let origin = &entry.origin;
        match origin.kind() {
            SourceKind::GitHub { url } => {
                let build = origin
                    .build
                    .as_ref()
                    .context("旧记录缺少 Git 提交，请用离线包恢复，或在源机器重新安装后再导出")?;
                Ok((
                    github::build(&config.plugins, &github::git_url(url)?, build).await?,
                    origin.clone(),
                ))
            }
            SourceKind::Release { repo, tag } => {
                release::prepare(&config.plugins, repo, Some(tag), expected_hash).await
            }
            SourceKind::File(source) => {
                let path = if let Some(dir) = files {
                    dir.join(relative_path)
                } else {
                    source.to_owned()
                };
                let path = path.canonicalize().with_context(|| {
                    format!(
                        "缺少本地插件 {}。可在 --files-dir 目录中提供相对路径为 {} 的程序",
                        path.display(),
                        relative_path
                    )
                })?;
                let candidate =
                    Candidate::prepare_checked(&config.plugins, &path, expected_hash).await?;
                Ok((candidate, Source::file(&path)?))
            }
        }
    }
}
