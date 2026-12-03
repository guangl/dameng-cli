use crate::blocking;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use tokio::process::Command;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use sha2::{Digest, Sha256};

use crate::catalog::Source;
use crate::install::{Candidate, github_url};

pub const TARGET: &str = env!("DM_TARGET");

pub fn repo_for_id(id: &str) -> Result<&str> {
    crate::catalog::validate_id(id)?;
    Ok(crate::discovery::DIRECTORY
        .iter()
        .find(|plugin| plugin.id == id)
        .map_or(&id[1..], |plugin| plugin.repo))
}

pub fn sha256(path: &Path) -> Result<String> {
    let mut input = File::open(path).with_context(|| format!("读取 {}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buf = [0; 64 * 1024];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(hex, "{byte:02x}")?;
    }
    Ok(hex)
}

pub async fn hash_file(path: &Path) -> Result<String> {
    let path = path.to_owned();
    blocking(move || sha256(&path)).await
}

pub async fn verify(path: &Path, expected: &str) -> Result<()> {
    ensure!(
        hash_file(path).await?.eq_ignore_ascii_case(expected),
        "{} 的 SHA-256 校验失败",
        path.display()
    );
    Ok(())
}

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

fn api(repo: &str) -> Result<String> {
    let url = github_url(repo)?;
    Ok(format!(
        "https://api.github.com/repos/{}/releases",
        &url["https://github.com/".len()..url.len() - 4]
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

pub async fn lookup(repo: &str, tag: Option<&str>) -> Result<Release> {
    let endpoint = match tag {
        None => "latest".into(),
        Some(tag) => {
            ensure!(
                !tag.is_empty() && !matches!(tag, "." | ".."),
                "无效的 Release 标签"
            );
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
        return Err(crate::diagnostics::CurlFailure(out.status)).with_context(|| {
            format!(
                "读取 {repo} Release 失败（{}）：{}",
                tag.unwrap_or("latest"),
                String::from_utf8_lossy(&out.stderr).trim()
            )
        });
    }
    let release: Release =
        serde_json::from_slice(&out.stdout).context("无效的 GitHub Release 响应")?;
    ensure!(
        !release.tag_name.is_empty() && tag.is_none_or(|t| t == release.tag_name),
        "Release 标签不匹配"
    );
    Ok(release)
}

async fn fetch_asset(repo: &str, asset: &Asset, dest: &Path) -> Result<()> {
    log::debug!("下载 Release 资源 {repo} {}", asset.name);
    let output = curl(
        &format!("{}/assets/{}", api(repo)?, asset.id),
        "Accept: application/octet-stream",
    )
    .stdout(Stdio::from(File::create(dest)?))
    .stderr(Stdio::piped())
    .spawn()
    .context("无法启动 curl")?
    .wait_with_output()
    .await?;
    if !output.status.success() {
        return Err(crate::diagnostics::CurlFailure(output.status)).with_context(|| {
            format!(
                "下载 {} 失败：{}",
                asset.name,
                String::from_utf8_lossy(&output.stderr).trim()
            )
        });
    }
    Ok(())
}

impl Release {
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
        let raw = format!(
            "{suffix}{}",
            if target.contains("windows") {
                ".exe"
            } else {
                ""
            }
        );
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
        let api_hash = asset
            .digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"));
        let checksum = self.assets.iter().find(|a| a.name == "SHA256SUMS");
        ensure!(
            api_hash.is_some() || checksum.is_some(),
            "Release 缺少 SHA-256 校验信息"
        );
        let tmp = tempfile::NamedTempFile::new()?;
        fetch_asset(repo, asset, tmp.path()).await?;
        let actual = hash_file(tmp.path()).await?;
        if let Some(hash) = api_hash {
            ensure!(
                actual.eq_ignore_ascii_case(hash),
                "{} 的 SHA-256 校验失败",
                asset.name
            );
        }
        if let Some(sums) = checksum {
            let tmp = tempfile::NamedTempFile::new()?;
            fetch_asset(repo, sums, tmp.path()).await?;
            let text = tokio::fs::read_to_string(tmp.path()).await?;
            let mut matches = text.lines().filter_map(|line| {
                let (hash, name) = line.split_once(char::is_whitespace)?;
                (name.trim_start().trim_start_matches('*') == asset.name).then_some(hash)
            });
            match (matches.next(), matches.next()) {
                (Some(hash), None) if hash.eq_ignore_ascii_case(&actual) => (),
                _ => bail!("SHA256SUMS 中 {} 的记录缺失、重复或不匹配", asset.name),
            }
        }
        let zip = asset.name.ends_with(".zip");
        if !zip && !asset.name.ends_with(".tar.gz") {
            tokio::fs::copy(tmp.path(), path).await?;
        } else {
            let archive = asset
                .name
                .trim_end_matches(".tar.gz")
                .trim_end_matches(".zip");
            let prefix = archive
                .strip_suffix(&format!("-{asset_target}"))
                .context("无效的平台后缀")?;
            let bin = prefix
                .strip_suffix(&format!("-{}", self.tag_name))
                .unwrap_or(prefix);
            let binary = format!(
                "{bin}{}",
                if asset_target.contains("windows") {
                    ".exe"
                } else {
                    ""
                }
            );
            ensure!(
                [archive, &binary].iter().all(|s| !s.is_empty()
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-+".contains(&c))),
                "不支持的压缩包名称"
            );
            extract(tmp.path(), zip, archive, &binary, path).await?;
        }
        Ok(())
    }
}

#[cfg(windows)]
fn windows_tar() -> Result<std::path::PathBuf> {
    // Git for Windows can put GNU tar ahead of the system's ZIP-capable bsdtar.
    let root = std::env::var_os("SystemRoot").context("无法定位 Windows 系统目录")?;
    Ok(Path::new(&root).join("System32").join("tar.exe"))
}

// Read only the named executable. Never extract archive paths into the filesystem.
async fn extract(archive: &Path, zip: bool, folder: &str, binary: &str, dest: &Path) -> Result<()> {
    let binary = binary.to_owned();
    let nested = format!("{folder}/{binary}");
    let matches = move |name: &str| {
        let name = name.strip_prefix("./").unwrap_or(name);
        name == binary || name == nested
    };
    if zip {
        #[cfg(windows)]
        let (tool, list, extract) = (windows_tar()?, "-tf", "-xOf");
        #[cfg(not(windows))]
        let (tool, list, extract) = (Path::new("unzip"), "-Z1", "-p");
        let names = Command::new(tool.as_os_str())
            .kill_on_drop(true)
            .arg(list)
            .arg(archive)
            .output()
            .await
            .with_context(|| format!("读取 ZIP 需要 {}", tool.display()))?;
        ensure!(names.status.success(), "读取 ZIP 目录失败");
        // The expected executable is ASCII. A localized filename elsewhere in
        // the ZIP can use the Windows console code page.
        let listing = String::from_utf8_lossy(&names.stdout);
        let mut names = listing.lines().filter(|n| matches(n));
        let member = names.next().context("ZIP 缺少插件程序")?;
        ensure!(names.next().is_none(), "ZIP 中插件程序重复");
        let mut cmd = Command::new(tool.as_os_str());
        cmd.arg(extract).arg(archive);
        #[cfg(windows)]
        cmd.args(["--no-recursion", "--"]);
        let status = cmd
            .kill_on_drop(true)
            .arg(member)
            .stdout(Stdio::from(File::create(dest)?))
            .status()
            .await?;
        ensure!(status.success(), "读取 ZIP 中的插件程序失败");
    } else {
        let archive = archive.to_owned();
        let dest = dest.to_owned();
        blocking(move || {
            let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(File::open(archive)?));
            let mut found = false;
            for entry in archive.entries()? {
                let mut entry = entry?;
                if entry.path()?.to_str().is_some_and(&matches) {
                    ensure!(
                        !found && entry.header().entry_type().is_file(),
                        "压缩包中插件程序重复或类型无效"
                    );
                    std::io::copy(&mut entry, &mut File::create(&dest)?)?;
                    found = true;
                }
            }
            ensure!(found, "压缩包中找不到插件程序");
            Ok(())
        })
        .await?;
    }
    Ok(())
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
    let origin = Source {
        source: github_url(repo)?.trim_end_matches(".git").into(),
        build: None,
        release_tag: Some(release.tag_name),
    };
    Ok((candidate, origin))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;

    #[tokio::test]
    async fn windows_tar_reads_only_the_named_zip_member() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        fs::create_dir(dir.join("sample-v1")).unwrap();
        fs::write(dir.join("sample-v1/sample.exe"), [0, 10, 13, 255]).unwrap();
        fs::write(dir.join("sample.exe"), "another binary").unwrap();
        let archive = dir.join("plugin release.zip");
        let dest = dir.join("download.exe");
        for duplicate in [false, true] {
            let mut tar = Command::new(windows_tar().unwrap());
            tar.current_dir(dir)
                .args(["-caf"])
                .arg(&archive)
                .arg("sample-v1");
            if duplicate {
                tar.arg("sample.exe");
            }
            assert!(tar.status().await.unwrap().success());
            let result = extract(&archive, true, "sample-v1", "sample.exe", &dest).await;
            if duplicate {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains("ZIP 中插件程序重复")
                );
            } else {
                result.unwrap();
                assert_eq!(fs::read(&dest).unwrap(), [0, 10, 13, 255]);
            }
        }
    }
}
