use std::fs::File;
use std::path::Path;
use std::process::Stdio;

use anyhow::{Context, Result, ensure};
use tokio::process::Command;

use super::executable_suffix;
use crate::runtime::blocking;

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

#[cfg(windows)]
fn windows_tar() -> Result<std::path::PathBuf> {
    // Git for Windows can put GNU tar ahead of the system's ZIP-capable bsdtar.
    let root = std::env::var_os("SystemRoot").context("无法定位 Windows 系统目录")?;
    Ok(Path::new(&root).join("System32").join("tar.exe"))
}

async fn extract_zip(archive: &Path, dest: &Path, member: &ProgramMember) -> Result<()> {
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
    let mut names = listing.lines().filter(|name| member.matches(name));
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
            let member = ProgramMember {
                binary: "sample.exe".into(),
                nested: "sample-v1/sample.exe".into(),
            };
            let result = extract_zip(&archive, &dest, &member).await;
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
