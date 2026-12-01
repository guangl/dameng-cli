use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, ensure};

use crate::builtin;
use crate::catalog::{self, Catalog, Installed, PluginInfo};

pub fn from_github(
    dir: &Path,
    repo: &str,
    rev: Option<&str>,
    package: Option<&str>,
    bin: Option<&str>,
    replace: bool,
) -> Result<String> {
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
    let url = format!("https://github.com/{repo}.git");
    let stage = tempfile::tempdir()?;
    let mut cargo = Command::new("cargo");
    cargo
        .args(["install", "--git", &url, "--locked", "--root"])
        .arg(stage.path());
    if let Some(rev) = rev {
        cargo.arg(format!("--rev={rev}"));
    }
    if let Some(bin) = bin {
        cargo.arg(format!("--bin={bin}"));
    }
    if let Some(package) = package {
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
    let source = rev.map_or_else(|| url.clone(), |rev| format!("{url}@{rev}"));
    install(dir, &binaries.pop().unwrap(), source, replace)
}

pub fn install(dir: &Path, path: &Path, source: String, replace: bool) -> Result<String> {
    ensure!(path.is_file(), "找不到插件程序 {}", path.display());
    let bins = catalog::bin_dir(dir);
    fs::create_dir_all(&bins)?;
    let candidate = tempfile::Builder::new()
        .prefix("plugin-")
        .suffix(std::env::consts::EXE_SUFFIX)
        .tempfile_in(&bins)?
        .into_temp_path();
    fs::copy(path, &candidate)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700))?;
    }
    let output = Command::new(fs::canonicalize(&candidate)?)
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
    let id = info.id.clone();
    ensure!(builtin::find(&id).is_none(), "{id} 为内置插件");
    let _lock = catalog::lock(dir, false)?;
    let mut store = Catalog::load(dir)?;
    ensure!(
        replace || !store.custom.contains_key(&id),
        "{id} 已安装，更新请使用 --replace"
    );
    let installed = Installed {
        info,
        source,
        executable: candidate.file_name().unwrap().to_str().unwrap().into(),
    };
    let old = store.custom.insert(id.clone(), installed);
    let published = candidate.keep()?;
    if let Err(err) = store.save(dir) {
        discard(published);
        return Err(err);
    }
    if let Some(old) = old {
        discard(bins.join(old.executable));
    }
    Ok(id)
}

pub fn remove(dir: &Path, id: &str) -> Result<()> {
    ensure!(builtin::find(id).is_none(), "内置插件可用 disable 停用");
    let _lock = catalog::lock(dir, false)?;
    let mut store = Catalog::load(dir)?;
    let old = store
        .custom
        .remove(id)
        .with_context(|| format!("找不到插件 {id}"))?;
    store.disabled.remove(id);
    store.save(dir)?;
    discard(catalog::bin_dir(dir).join(old.executable));
    Ok(())
}

fn discard(path: PathBuf) {
    if let Err(e) = fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("旧程序 {} 清理失败：{e}", path.display());
    }
}
