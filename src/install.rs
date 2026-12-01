use crate::blocking;
use std::fs;
use std::path::{Path, PathBuf};
use tokio::process::Command;

use anyhow::{Context, Result, ensure};

use crate::catalog::{Catalog, GitBuild, Installed, PluginInfo, Source};
use crate::config::Config;
use tempfile::TempPath;

pub fn github_url(repo: &str) -> Result<String> {
    let repo = repo
        .strip_prefix("https://github.com/")
        .unwrap_or(repo)
        .trim_end_matches('/');
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    let parts: Vec<_> = repo.split('/').collect();
    ensure!(
        parts.len() == 2
            && parts.iter().all(|s| !s.is_empty()
                && *s != "."
                && *s != ".."
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))),
        "GitHub 仓库应为 OWNER/REPO 或 https://github.com/OWNER/REPO"
    );
    Ok(format!("https://github.com/{repo}.git"))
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
    ensure!(
        matches!(sha.len(), 40 | 64) && sha.bytes().all(|c| c.is_ascii_hexdigit()),
        "无效的 Git 提交"
    );
    Ok(sha.into())
}

pub async fn build_github(plugins: &Path, url: &str, build: &GitBuild) -> Result<Candidate> {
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
    let mut binaries = fs::read_dir(stage.path().join("bin"))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    ensure!(
        binaries.len() == 1,
        "需要一个插件程序；可用 --bin 指定二进制目标"
    );
    Candidate::prepare(plugins, &binaries.pop().unwrap()).await
}

async fn read_info(path: &Path) -> Result<PluginInfo> {
    log::trace!("读取插件元数据 {}", path.display());
    let mut cmd = Command::new(tokio::fs::canonicalize(path).await?);
    cmd.kill_on_drop(true).arg("--dameng-plugin-info");
    let output = tokio::time::timeout(std::time::Duration::from_secs(5), cmd.output())
        .await
        .with_context(|| format!("插件元数据探测超时（5 秒）：{}", path.display()))?
        .context("无法启动插件，请使用本平台编译的 Rust 可执行文件")?;
    ensure!(
        output.status.success(),
        "插件元数据命令失败（{}）：{}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let info: PluginInfo =
        toml::from_str(std::str::from_utf8(&output.stdout)?).context("无效的插件元数据")?;
    info.validate()?;
    Ok(info)
}

// A downloaded binary may lack execute permission or live on a noexec mount.
// Probe those through the same private executable copy used during installation.
pub async fn source_info(plugins: &Path, path: &Path) -> Result<PluginInfo> {
    ensure!(path.is_file(), "找不到插件程序 {}", path.display());
    match read_info(path).await {
        Err(err)
            if err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) =>
        {
            Ok(Candidate::prepare(plugins, path).await?.info)
        }
        result => result,
    }
}

pub enum Publish {
    Install { replace: bool },
    Upgrade(Installed),
    Restore(Option<Installed>),
}

pub struct Candidate {
    path: TempPath,
    pub info: PluginInfo,
}
impl Candidate {
    pub async fn prepare(plugins: &Path, path: &Path) -> Result<Self> {
        Self::prepare_checked(plugins, path, None).await
    }

    pub async fn prepare_checked(
        plugins: &Path,
        path: &Path,
        expected: Option<&str>,
    ) -> Result<Self> {
        ensure!(path.is_file(), "找不到插件程序 {}", path.display());
        tokio::fs::create_dir_all(plugins).await?;
        let candidate = tempfile::Builder::new()
            .prefix("plugin-")
            .suffix(std::env::consts::EXE_SUFFIX)
            .tempfile_in(plugins)?
            .into_temp_path();
        tokio::fs::copy(path, &candidate).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700)).await?;
        }
        if let Some(hash) = expected {
            crate::release::verify(&candidate, hash).await?;
        }
        let info = read_info(&candidate).await?;
        Ok(Self {
            path: candidate,
            info,
        })
    }

    pub async fn same_binary(&self, path: &Path) -> Result<bool> {
        Ok(crate::release::hash_file(&self.path).await? == crate::release::hash_file(path).await?)
    }

    pub async fn publish(self, config: &Config, origin: Source, mode: Publish) -> Result<String> {
        let config = config.clone();
        blocking(move || self.publish_sync(&config, origin, mode)).await
    }

    fn publish_sync(self, config: &Config, origin: Source, mode: Publish) -> Result<String> {
        let Self {
            path: candidate,
            info,
        } = self;
        let id = info.id.clone();
        let db = Catalog::open(&config.data)?;
        let old = db.installed(&id)?;
        let (replace, previous) = match &mode {
            Publish::Install { replace } => (*replace, None),
            Publish::Upgrade(old) => (true, Some(old)),
            Publish::Restore(old) => (old.is_some(), old.as_ref()),
        };
        if let Some(previous) = previous {
            ensure!(id == previous.info.id, "来源插件 ID 已变化");
            ensure!(
                old.as_ref()
                    .is_some_and(|p| p.executable == previous.executable),
                "{id} 已被其他进程修改，请重新检查"
            );
        }
        ensure!(
            replace || old.is_none(),
            "{id} 已安装，更新请使用 --replace"
        );
        let installed = Installed {
            info,
            origin,
            index: match mode {
                Publish::Upgrade(_) => old.as_ref().and_then(|p| p.index.clone()),
                _ => None,
            },
            executable: candidate.file_name().unwrap().to_str().unwrap().into(),
        };
        let published = candidate.keep()?;
        if let Err(err) = installed.write(&db.conn) {
            discard(published);
            return Err(err);
        }
        if let Some(old) = old {
            discard(config.plugins.join(old.executable));
        }
        log::info!(
            "已安装 {id} version={} source={}",
            installed.info.version,
            installed.origin.kind()
        );
        Ok(id)
    }
}

pub fn remove(config: &Config, id: &str) -> Result<()> {
    let db = Catalog::open(&config.data)?;
    let old = db
        .installed(id)?
        .with_context(|| format!("找不到插件 {id}"))?;
    db.conn.execute("DELETE FROM plugins WHERE id=?", [id])?;
    discard(config.plugins.join(old.executable));
    Ok(())
}

fn discard(path: PathBuf) {
    if let Err(e) = fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("旧程序 {} 清理失败：{e}", path.display());
        eprintln!("旧程序 {} 清理失败：{e}", path.display());
    }
}
