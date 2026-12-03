use std::fs::File;
use std::path::Path;
use std::process::Stdio;

use anyhow::{Context, Result, ensure};
use tokio::process::Command;

use super::executable_suffix;
use crate::blocking;

// Only read the named executable. Archive paths never become filesystem destinations.
struct ProgramMember {
    binary: String,
    nested: String,
}

impl ProgramMember {
    fn new(folder: &str, target: &str, tag: &str) -> Result<Self> {
        let prefix = folder
            .strip_suffix(&format!("-{target}"))
            .context("无效的平台后缀")?;
        let name = prefix.strip_suffix(&format!("-{tag}")).unwrap_or(prefix);
        let binary = format!("{name}{}", executable_suffix(target));
        ensure!(
            [folder, &binary].iter().all(|s| !s.is_empty()
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-+".contains(&c))),
            "不支持的压缩包名称"
        );
        let nested = format!("{folder}/{binary}");
        Ok(Self { binary, nested })
    }

    fn matches(&self, name: &str) -> bool {
        let name = name.strip_prefix("./").unwrap_or(name);
        name == self.binary || name == self.nested
    }
}

pub(super) async fn write_program(
    source: &Path,
    dest: &Path,
    asset: &str,
    target: &str,
    tag: &str,
) -> Result<()> {
    let zip = asset.ends_with(".zip");
    if !zip && !asset.ends_with(".tar.gz") {
        tokio::fs::copy(source, dest).await?;
        return Ok(());
    }
    let folder = asset.trim_end_matches(".tar.gz").trim_end_matches(".zip");
    let member = ProgramMember::new(folder, target, tag)?;
    if zip {
        extract_zip(source, dest, &member).await
    } else {
        let source = source.to_owned();
        let dest = dest.to_owned();
        blocking(move || extract_tar_gz(&source, &dest, &member)).await
    }
}

async fn extract_zip(archive: &Path, dest: &Path, member: &ProgramMember) -> Result<()> {
    let names = Command::new("unzip")
        .kill_on_drop(true)
        .arg("-Z1")
        .arg(archive)
        .output()
        .await
        .context("读取 ZIP 需要 unzip")?;
    ensure!(names.status.success(), "读取 ZIP 目录失败");
    let listing = std::str::from_utf8(&names.stdout)?;
    let mut names = listing.lines().filter(|name| member.matches(name));
    let name = names.next().context("ZIP 缺少插件程序")?;
    ensure!(names.next().is_none(), "ZIP 中插件程序重复");
    let status = Command::new("unzip")
        .kill_on_drop(true)
        .arg("-p")
        .arg(archive)
        .arg(name)
        .stdout(Stdio::from(File::create(dest)?))
        .status()
        .await?;
    ensure!(status.success(), "读取 ZIP 中的插件程序失败");
    Ok(())
}

fn extract_tar_gz(archive: &Path, dest: &Path, member: &ProgramMember) -> Result<()> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(File::open(archive)?));
    let mut found = false;
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry
            .path()?
            .to_str()
            .is_some_and(|name| member.matches(name))
        {
            ensure!(
                !found && entry.header().entry_type().is_file(),
                "压缩包中插件程序重复或类型无效"
            );
            std::io::copy(&mut entry, &mut File::create(dest)?)?;
            found = true;
        }
    }
    ensure!(found, "压缩包中找不到插件程序");
    Ok(())
}
