use std::process::Stdio;

use anyhow::{Context, Result, ensure};
use tokio::process::Command;

use super::{Asset, Release};
use crate::sources::github::repo_slug;

fn api(repo: &str) -> Result<String> {
    Ok(format!(
        "https://api.github.com/repos/{}/releases",
        repo_slug(repo)?
    ))
}

fn curl(url: &str, accept: &str) -> Command {
    let mut cmd = Command::new("curl");
    cmd.kill_on_drop(true).args([
        "-q",
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "15",
        "--max-time",
        "300",
        "--header",
        accept,
        "--url",
        url,
    ]);
    cmd
}

pub fn validate_tag(tag: &str) -> Result<()> {
    ensure!(
        !tag.trim().is_empty() && !matches!(tag, "." | "..") && !tag.chars().any(char::is_control),
        "无效的 Release 标签"
    );
    Ok(())
}

pub async fn lookup(repo: &str, tag: Option<&str>) -> Result<Release> {
    let endpoint = match tag {
        None => "latest".into(),
        Some(tag) => {
            validate_tag(tag)?;
            let mut encoded = String::new();
            for b in tag.bytes() {
                if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                    encoded.push(b as char);
                } else {
                    use std::fmt::Write;
                    write!(encoded, "%{b:02X}")?;
                }
            }
            format!("tags/{encoded}")
        }
    };
    let url = format!("{}/{endpoint}", api(repo)?);
    log::debug!("查询 Release {url}");
    let out = curl(&url, "Accept: application/vnd.github+json")
        .output()
        .await
        .context("无法启动 curl")?;
    if !out.status.success() {
        return Err(crate::runtime::diagnostics::CurlFailure(out.status)).with_context(|| {
            format!(
                "读取 {repo} Release 失败（{}）：{}",
                tag.unwrap_or("latest"),
                String::from_utf8_lossy(&out.stderr).trim()
            )
        });
    }
    let release: Release =
        serde_json::from_slice(&out.stdout).context("无效的 GitHub Release 响应")?;
    validate_tag(&release.tag_name)?;
    ensure!(
        tag.is_none_or(|t| t == release.tag_name),
        "Release 标签不匹配"
    );
    Ok(release)
}

impl Asset {
    pub(super) async fn fetch(&self, repo: &str) -> Result<tempfile::NamedTempFile> {
        let tmp = tempfile::NamedTempFile::new()?;
        log::debug!("下载 Release 资源 {repo} {}", self.name);
        let output = curl(
            &format!("{}/assets/{}", api(repo)?, self.id),
            "Accept: application/octet-stream",
        )
        .stdout(Stdio::from(tmp.reopen()?))
        .stderr(Stdio::piped())
        .spawn()
        .context("无法启动 curl")?
        .wait_with_output()
        .await?;
        if !output.status.success() {
            return Err(crate::runtime::diagnostics::CurlFailure(output.status)).with_context(
                || {
                    format!(
                        "下载 {} 失败：{}",
                        self.name,
                        String::from_utf8_lossy(&output.stderr).trim()
                    )
                },
            );
        }
        Ok(tmp)
    }
}
