use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, ensure};

use crate::builtin;
use crate::catalog::{Catalog, GitBuild, Installed, PluginInfo};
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

pub fn head(url: &str) -> Result<String> {
    let result = Command::new("git")
        .args(["ls-remote", "--exit-code", url, "HEAD"])
        .output()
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

pub fn build_github(plugins: &Path, url: &str, build: &GitBuild) -> Result<Candidate> {
    let stage = tempfile::tempdir()?;
    let mut cargo = Command::new("cargo");
    cargo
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
        .context("无法启动 Cargo，请先安装 Rust 工具链")?;
    ensure!(status.success(), "GitHub 插件编译失败（{status}）");
    let mut binaries = fs::read_dir(stage.path().join("bin"))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    ensure!(
        binaries.len() == 1,
        "需要一个插件程序；可用 --bin 指定二进制目标"
    );
    Candidate::prepare(plugins, &binaries.pop().unwrap())
}

fn read_info(path: &Path) -> Result<PluginInfo> {
    let output = Command::new(fs::canonicalize(path)?)
        .arg("--dameng-plugin-info")
        .output()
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
    ensure!(builtin::find(&info.id).is_none(), "{} 为内置插件", info.id);
    Ok(info)
}

// A downloaded binary may lack execute permission or live on a noexec mount.
// Probe those through the same private executable copy used during installation.
pub fn source_info(plugins: &Path, path: &Path) -> Result<PluginInfo> {
    ensure!(path.is_file(), "找不到插件程序 {}", path.display());
    match read_info(path) {
        Err(err)
            if err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) =>
        {
            Ok(Candidate::prepare(plugins, path)?.info)
        }
        result => result,
    }
}

pub struct Candidate {
    path: TempPath,
    pub info: PluginInfo,
}
impl Candidate {
    pub fn prepare(plugins: &Path, path: &Path) -> Result<Self> {
        ensure!(path.is_file(), "找不到插件程序 {}", path.display());
        fs::create_dir_all(plugins)?;
        let candidate = tempfile::Builder::new()
            .prefix("plugin-")
            .suffix(std::env::consts::EXE_SUFFIX)
            .tempfile_in(plugins)?
            .into_temp_path();
        fs::copy(path, &candidate)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700))?;
        }
        let info = read_info(&candidate)?;
        Ok(Self {
            path: candidate,
            info,
        })
    }

    pub fn publish(
        self,
        config: &Config,
        source: String,
        build: Option<GitBuild>,
        replace: bool,
        previous: Option<&Installed>,
    ) -> Result<String> {
        let Self {
            path: candidate,
            info,
        } = self;
        let id = info.id.clone();
        let db = Catalog::open(&config.data)?;
        let old = db.installed(&id)?;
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
            source,
            build,
            index: previous.and_then(|_| old.as_ref()?.index.clone()),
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
        Ok(id)
    }
}

pub fn remove(config: &Config, id: &str) -> Result<()> {
    ensure!(builtin::find(id).is_none(), "内置目录项随 dm-cli 一起安装");
    let db = Catalog::open(&config.data)?;
    let old = db
        .installed(id)?
        .with_context(|| format!("找不到插件 {id}"))?;
    db.conn
        .execute("DELETE FROM plugins WHERE id=? AND origin<>'builtin'", [id])?;
    discard(config.plugins.join(old.executable));
    Ok(())
}

fn discard(path: PathBuf) {
    if let Err(e) = fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("旧程序 {} 清理失败：{e}", path.display());
    }
}
