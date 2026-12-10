use std::fs;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use tokio::process::Command;

use crate::catalog::{GitBuild, Source};
use crate::plugins::install::Candidate;

pub fn repo_slug(repo: &str) -> Result<&str> {
    let repo = repo
        .strip_prefix("https://github.com/")
        .unwrap_or(repo)
        .trim_end_matches('/');
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    fn valid_part(part: &str) -> bool {
        !matches!(part, "" | "." | "..")
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
    }
    ensure!(
        repo.split_once('/')
            .is_some_and(|(owner, name)| valid_part(owner) && valid_part(name)),
        "GitHub 仓库应为 OWNER/REPO 或 https://github.com/OWNER/REPO"
    );
    Ok(repo)
}

pub fn git_url(repo: &str) -> Result<String> {
    Ok(format!("https://github.com/{}.git", repo_slug(repo)?))
}

fn is_commit_sha(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|c| c.is_ascii_hexdigit())
}

pub async fn head(url: &str) -> Result<String> {
    log::debug!("查询 Git HEAD {url}");
    let result = Command::new("git")
        .kill_on_drop(true)
        .args(["ls-remote", "--exit-code", url, "HEAD"])
        .output()
        .await
        .context("无法启动 Git")?;
    ensure!(
        result.status.success(),
        "无法读取 {url} 的 HEAD：{}",
        String::from_utf8_lossy(&result.stderr).trim()
    );
    let text = std::str::from_utf8(&result.stdout)?;
    let sha = text
        .split_once(char::is_whitespace)
        .context("远程仓库未返回 HEAD")?
        .0;
    ensure!(is_commit_sha(sha), "无效的 Git 提交");
    Ok(sha.into())
}

pub async fn build(plugins: &Path, url: &str, build: &GitBuild) -> Result<Candidate> {
    // Older manifests may contain an abbreviated commit or a movable ref.
    let revision = &build.revision;
    ensure!(
        (4..=64).contains(&revision.len()) && revision.bytes().all(|c| c.is_ascii_hexdigit()),
        "旧记录缺少固定 Git 提交，请用原机器导出的离线包恢复"
    );
    let (candidate, resolved) = build_resolved(plugins, url, build).await?;
    ensure!(
        resolved.starts_with(&revision.to_ascii_lowercase()),
        "Git 提交与清单不匹配"
    );
    Ok(candidate)
}

async fn build_resolved(
    plugins: &Path,
    url: &str,
    build: &GitBuild,
) -> Result<(Candidate, String)> {
    let stage = tempfile::tempdir()?;
    log::debug!("编译 GitHub 插件 {url} rev={}", build.revision);
    let mut cargo = Command::new("cargo");
    cargo
        .kill_on_drop(true)
        .args(["install", "--git", url, "--locked", "--root"])
        .arg(stage.path())
        // Avoid accidentally publishing another checkout's binary from a shared target directory.
        .arg("--target-dir")
        .arg(stage.path().join("build"));
    cargo.arg(format!("--rev={}", build.revision));
    if let Some(bin) = &build.bin {
        cargo.arg(format!("--bin={bin}"));
    }
    if let Some(package) = &build.package {
        cargo.arg("--").arg(package);
    }
    let status = cargo
        .status()
        .await
        .context("无法启动 Cargo，请先安装 Rust 工具链")?;
    ensure!(status.success(), "GitHub 插件编译失败（{status}）");
    let binaries = fs::read_dir(stage.path().join("bin"))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    let [binary] = binaries.as_slice() else {
        anyhow::bail!("需要一个插件程序；可用 --bin 指定二进制目标");
    };
    let resolved = cargo_install_revision(stage.path())?;
    Ok((Candidate::prepare(plugins, binary).await?, resolved))
}

fn cargo_install_revision(root: &Path) -> Result<String> {
    // Cargo records its resolved commit in the fresh, single-package install root.
    let receipt: toml::Table = toml::from_str(&fs::read_to_string(root.join(".crates.toml"))?)?;
    let revision = receipt
        .get("v1")
        .and_then(|v| v.as_table())
        .filter(|packages| packages.len() == 1)
        .and_then(|packages| packages.keys().next())
        .and_then(|key| key.strip_suffix(')')?.rsplit_once('#'))
        .map(|(_, sha)| sha)
        .filter(|sha| is_commit_sha(sha))
        .context("Cargo 安装记录缺少已构建的 Git 提交")?;
    Ok(revision.to_owned())
}

pub async fn prepare(
    plugins: &Path,
    repo: &str,
    rev: Option<String>,
    package: Option<String>,
    bin: Option<String>,
) -> Result<(Candidate, Source)> {
    let url = git_url(repo)?;
    let pinned = rev.is_some();
    let mut options = GitBuild {
        revision: match rev {
            Some(revision) => revision,
            None => head(&url).await?,
        },
        package,
        bin,
    };
    let (candidate, resolved) = build_resolved(plugins, &url, &options).await?;
    options.revision = resolved;
    let source = if pinned {
        format!("{url}@{}", options.revision)
    } else {
        url
    };
    Ok((
        candidate,
        Source {
            source,
            build: Some(options),
            release_tag: None,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_and_release_urls_use_the_same_owner_and_repository() {
        for input in [
            "Owner/tool-name",
            "Owner/tool-name.git",
            "https://github.com/Owner/tool-name.git/",
        ] {
            assert_eq!(repo_slug(input).unwrap(), "Owner/tool-name");
            assert_eq!(
                git_url(input).unwrap(),
                "https://github.com/Owner/tool-name.git"
            );
        }
        for input in [
            "Owner",
            "Owner/../tool",
            "Owner/tool/extra",
            "Owner/tool?ref=main",
        ] {
            assert!(repo_slug(input).is_err(), "{input}");
        }
    }
}
