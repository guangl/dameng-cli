use crate::blocking;
use std::fs;
use std::path::{Path, PathBuf};
use tokio::process::Command;

use anyhow::{Context, Result, ensure};

use crate::catalog::{Catalog, GitBuild, Installed, PluginInfo, Source, validate_id};
use crate::config::Config;
use crate::hooks::{self, Hook};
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
    let document = std::str::from_utf8(&output.stdout).context("插件元数据需要 UTF-8")?;
    let info: PluginInfo = if document.trim_start().starts_with('{') {
        serde_json::from_str(document).context("无效的插件元数据（JSON）")?
    } else {
        toml::from_str(document).context("无效的插件元数据（TOML）")?
    };
    info.validate_fields()?;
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
    Restore(Option<Installed>, Option<String>),
}

fn temporary_program(plugins: &Path) -> Result<TempPath> {
    Ok(tempfile::Builder::new()
        .prefix("plugin-")
        .suffix(std::env::consts::EXE_SUFFIX)
        .tempfile_in(plugins)?
        .into_temp_path())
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
        let candidate = temporary_program(plugins)?;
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

    pub async fn publish(
        mut self,
        config: &Config,
        origin: Source,
        mode: Publish,
    ) -> Result<PluginInfo> {
        let legacy_id = match &mode {
            Publish::Upgrade(previous) if previous.legacy_id.as_ref() == Some(&self.info.id) => {
                Some(std::mem::replace(
                    &mut self.info.id,
                    previous.info.id.clone(),
                ))
            }
            Publish::Restore(_, legacy) => legacy.clone(),
            _ => None,
        };
        validate_id(&self.info.id)?;
        let id = self.info.id.clone();
        let _lock = hooks::lock(&config.data, &id)?;
        let old = Catalog::lookup(&config.data, &id).await?;
        let (replace, previous) = match &mode {
            Publish::Install { replace } => (*replace, None),
            Publish::Upgrade(old) => (true, Some(old)),
            Publish::Restore(old, _) => (old.is_some(), old.as_ref()),
        };
        let restoring = matches!(mode, Publish::Restore(_, _));
        if let Some(previous) = previous {
            ensure!(id == previous.info.id, "来源插件 ID 已变化");
            ensure!(
                old.as_ref()
                    .is_some_and(|p| p.executable == previous.executable
                        && (!restoring || p.info.local_command == previous.info.local_command)),
                "{id} 已被其他进程修改，请重新检查"
            );
        }
        ensure!(
            replace || old.is_none(),
            "{id} 已安装，更新请使用 --replace"
        );
        let requested_name = self.info.local_command.clone();
        if let Some(name) = &requested_name {
            Catalog::read(&config.data)?.check_local_command(&id, name)?;
        } else if let Some(previous) = &old {
            self.info
                .local_command
                .clone_from(&previous.info.local_command);
        }
        let (pre, post) = if old.is_some() {
            (Hook::PreUpgrade, Hook::PostUpgrade)
        } else {
            (Hook::PreInstall, Hook::PostInstall)
        };
        let previous_version = old.as_ref().map(|p| p.info.version.as_str());
        let data_id = old.as_ref().map_or(id.as_str(), Installed::data_id);
        hooks::run(
            config,
            &self.path,
            &self.info,
            pre,
            previous_version,
            data_id,
        )
        .await?;

        let mut save_current = false;
        if let Some(old) = &old {
            let active = config.plugins.join(&old.executable);
            save_current = active.is_file()
                && (old.origin != origin
                    || old.info.version != self.info.version
                    || !self.same_binary(&active).await?);
        }
        let source_kind = origin.kind();
        let keep_index = matches!(mode, Publish::Upgrade(_));
        let mut installed = Installed {
            legacy_id,
            legacy_data_dir: old.as_ref().is_some_and(|p| p.legacy_data_dir),
            info: self.info,
            origin,
            index: None,
            executable: self.path.file_name().unwrap().to_str().unwrap().into(),
        };
        let data = config.data.clone();
        let (published, info, obsolete) = blocking(move || {
            let mut db = Catalog::open(&data)?;
            if restoring {
                db.check_restore_command(&installed.info)?;
            } else if let Some(name) = requested_name {
                db.check_local_command(&installed.info.id, &name)?;
            }
            if keep_index {
                installed.index = db.installed(&installed.info.id)?.and_then(|p| p.index);
            }
            let published = self.path.keep()?;
            match db.publish(&installed, save_current) {
                Ok(obsolete) => Ok((published, installed.info, obsolete)),
                Err(err) => {
                    discard(published);
                    Err(err)
                }
            }
        })
        .await?;
        if let Some(executable) = obsolete {
            discard(config.plugins.join(executable));
        }
        if let Some(old) = old.as_ref().filter(|_| !save_current) {
            discard(config.plugins.join(&old.executable));
        }
        log::info!("已安装 {id} version={} source={source_kind}", info.version);
        hooks::run(config, &published, &info, post, previous_version, data_id)
            .await
            .with_context(|| {
                let message = format!("{id} {} 已安装，后置钩子未完成", info.version);
                if save_current {
                    format!("{message}。可用 dm rollback {id} 恢复上一版程序")
                } else {
                    message
                }
            })?;
        Ok(info)
    }
}

pub fn rollback(config: &Config, id: &str) -> Result<()> {
    let _lock = hooks::lock(&config.data, id)?;
    let mut db = Catalog::open(&config.data)?;
    let current = db
        .installed(id)?
        .with_context(|| format!("找不到插件 {id}"))?;
    let tx = db.conn.transaction()?;
    let mut previous = crate::catalog::take_previous(&tx, id)?
        .with_context(|| format!("{id} 没有可回退的上一版程序"))?;
    let path = config.plugins.join(&previous.executable);
    ensure!(
        path.is_file(),
        "找不到 {id} 的上一版程序 {}",
        path.display()
    );
    // Concurrent probes identify an installation by its executable name. Reactivating
    // the old name would let work started before the upgrade overwrite this rollback.
    let restored = temporary_program(&config.plugins)?;
    fs::copy(&path, &restored)?;
    previous.executable = restored.file_name().unwrap().to_str().unwrap().to_owned();
    previous.info.local_command = current.info.local_command;
    previous.index = None;
    previous.write(&tx)?;
    let restored = restored.keep()?;
    if let Err(err) = tx.commit() {
        discard(restored);
        return Err(err.into());
    }
    discard(path);
    discard(config.plugins.join(current.executable));
    println!(
        "已回退 {id} {} → {}",
        current.info.version, previous.info.version
    );
    Ok(())
}

pub fn command_prefix(home: Option<&Path>) -> String {
    match home {
        Some(path) => format!("dm --home {}", shell_path(path)),
        None => "dm".to_owned(),
    }
}

pub fn print_example(config: &Config, info: &PluginInfo, home: Option<&Path>) {
    let prefix = command_prefix(home);
    // Resolve the current name just as dispatch would, including any concurrent rename.
    match Catalog::read(&config.data).and_then(|db| db.resolve_command(&info.id)) {
        Ok(Some(installed)) => {
            let example =
                installed.info.capabilities.example.as_deref().or_else(|| {
                    crate::discovery::default_example(&info.id, &installed.origin.source)
                });
            if let Some(example) = example {
                println!(
                    "用法示例：{prefix} {} {example}",
                    installed.info.command_name()
                );
            } else {
                println!(
                    "查看插件详情：{prefix} show {}",
                    installed.info.command_name()
                );
            }
            return;
        }
        Ok(None) => return,
        Err(err) => eprintln!("暂无法显示 {} 的示例命令：{err}", info.id),
    }
    println!("查看插件详情：{prefix} show {}", info.id);
}

// Quote a displayed path for the supported Unix shells or for PowerShell on Windows.
fn shell_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    #[cfg(unix)]
    let quoted = path.replace('\'', "'\\''");
    #[cfg(not(unix))]
    let quoted = path.replace('\'', "''");
    format!("'{quoted}'")
}

pub async fn remove(config: &Config, selector: &str) -> Result<String> {
    let id = Catalog::read(&config.data)?
        .select_installed(selector)?
        .info
        .id;
    let _lock = hooks::lock(&config.data, &id)?;
    let old = Catalog::read(&config.data)?.select_installed(selector)?;
    ensure!(old.info.id == id, "插件执行名已变更，请重试");
    let path = config.plugins.join(&old.executable);
    let data_id = old.data_id();
    hooks::run(config, &path, &old.info, Hook::PreRemove, None, data_id).await?;
    let data = config.data.clone();
    let key = id.to_owned();
    let previous = blocking(move || Catalog::open(&data)?.uninstall(&key)).await?;
    if let Some(executable) = previous {
        discard(config.plugins.join(executable));
    }
    let result = hooks::run(config, &path, &old.info, Hook::PostRemove, None, data_id).await;
    discard(path);
    result.with_context(|| format!("{id} 已移除，后置钩子未完成"))?;
    Ok(id)
}

fn discard(path: PathBuf) {
    if let Err(e) = fs::remove_file(&path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("旧程序 {} 清理失败：{e}", path.display());
        eprintln!("旧程序 {} 清理失败：{e}", path.display());
    }
}
