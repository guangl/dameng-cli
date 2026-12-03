use crate::blocking;
use crate::diagnostics::outln;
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

pub fn require_program(path: &Path, message: std::fmt::Arguments<'_>) -> Result<()> {
    let metadata = fs::metadata(path).with_context(|| message.to_string())?;
    ensure!(metadata.is_file(), "{message}");
    Ok(())
}

// A downloaded binary may lack execute permission or live on a noexec mount.
// Probe those through the same private executable copy used during installation.
pub async fn source_info(plugins: &Path, path: &Path) -> Result<PluginInfo> {
    require_program(path, format_args!("找不到插件程序 {}", path.display()))?;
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
        require_program(path, format_args!("找不到插件程序 {}", path.display()))?;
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
        self,
        config: &Config,
        origin: Source,
        mode: Publish,
    ) -> Result<PluginInfo> {
        let outcome = self.stage(config, origin, mode).await?;
        let info = outcome.installed.info.clone();
        commit_batch(config, Vec::new(), vec![outcome]).await?;
        Ok(info)
    }

    pub async fn stage(
        mut self,
        config: &Config,
        origin: Source,
        mode: Publish,
    ) -> Result<StagedInstall> {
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
        let lock = hooks::lock(&config.data, &id)?;
        let old = Catalog::lookup(&config.data, &id).await?;
        let (replace, previous) = match &mode {
            Publish::Install { replace } => (*replace, None),
            Publish::Upgrade(old) => (true, Some(old)),
            Publish::Restore(old, _) => (old.is_some(), old.as_ref()),
        };
        if let Some(previous) = previous {
            ensure!(id == previous.info.id, "来源插件 ID 已变化");
            ensure!(
                old.as_ref()
                    .is_some_and(|p| p.executable == previous.executable
                        && (!matches!(mode, Publish::Restore(..))
                            || p.info.local_command == previous.info.local_command)),
                "{id} 已被其他进程修改，请重新检查"
            );
        }
        ensure!(
            replace || old.is_none(),
            "{id} 已安装，更新请使用 --replace"
        );
        let requested_name = self.info.local_command.clone();
        if let Some(name) = &requested_name {
            if !matches!(mode, Publish::Restore(..)) {
                Catalog::read(&config.data)?.check_local_command(&id, name)?;
            }
        } else if let Some(previous) = &old {
            self.info
                .local_command
                .clone_from(&previous.info.local_command);
        }
        let save_current = if let Some(old) = &old {
            let active = config.plugins.join(&old.executable);
            active.is_file()
                && (old.origin != origin
                    || old.info.version != self.info.version
                    || !self.same_binary(&active).await?)
        } else {
            false
        };
        let keep_index = matches!(mode, Publish::Upgrade(_));
        let installed = Installed {
            legacy_id,
            legacy_data_dir: old.as_ref().is_some_and(|p| p.legacy_data_dir),
            info: self.info,
            origin,
            index: None,
            executable: self.path.file_name().unwrap().to_str().unwrap().into(),
        };
        Ok(StagedInstall {
            path: self.path,
            installed,
            old,
            restoring: matches!(mode, Publish::Restore(..)),
            save_current,
            obsolete: None,
            check_alias: requested_name.is_some(),
            keep_index,
            _lock: lock,
        })
    }
}

pub struct StagedInstall {
    path: TempPath,
    installed: Installed,
    old: Option<Installed>,
    restoring: bool,
    save_current: bool,
    obsolete: Option<String>,
    check_alias: bool,
    keep_index: bool,
    _lock: fs::File,
}

impl StagedInstall {
    async fn hook(&self, config: &Config, install: Hook, upgrade: Hook) -> Result<()> {
        let info = &self.installed.info;
        let (hook, previous, data_id) = match &self.old {
            Some(old) => (upgrade, Some(old.info.version.as_str()), old.data_id()),
            None => (install, None, info.id.as_str()),
        };
        hooks::run(config, &self.path, info, hook, previous, data_id).await
    }
}

// Keep the catalog locked until every name has been checked and the caller commits.
fn write_batch(
    data: &Path,
    renames: &[(Installed, String)],
    installs: &mut [StagedInstall],
) -> Result<Catalog> {
    let db = Catalog::open(data)?;
    db.conn.execute_batch("BEGIN TRANSACTION")?;
    for (old, alias) in renames {
        let changed = db.conn.execute(
            "UPDATE plugins SET local_command=? WHERE id=? AND executable=?
             AND local_command IS NOT DISTINCT FROM ?",
            duckdb::params![alias, old.info.id, old.executable, old.info.local_command],
        )?;
        ensure!(changed == 1, "{} 已被其他进程修改，请重试", old.info.id);
    }
    for item in installs.iter_mut() {
        let plugin = &mut item.installed;
        if item.keep_index {
            plugin.index = db.installed(&plugin.info.id)?.and_then(|p| p.index);
        }
        item.obsolete = db.write_install(plugin, item.save_current)?;
    }
    // All lookups now see the final command owners, including replaced binaries.
    for (old, alias) in renames {
        db.check_local_command(&old.info.id, alias)?;
    }
    for item in installs.iter() {
        if item.restoring {
            db.check_restore_command(&item.installed.info)?;
        } else if item.check_alias {
            let info = &item.installed.info;
            db.check_local_command(&info.id, info.command_name())?;
        }
    }
    Ok(db)
}

pub async fn commit_batch(
    config: &Config,
    renames: Vec<(Installed, String)>,
    mut installs: Vec<StagedInstall>,
) -> Result<()> {
    if renames.is_empty() && installs.is_empty() {
        return Ok(());
    }
    let _locks = renames
        .iter()
        .map(|(old, _)| hooks::lock(&config.data, &old.info.id))
        .collect::<Result<Vec<_>>>()?;
    for item in &installs {
        item.hook(config, Hook::PreInstall, Hook::PreUpgrade)
            .await?;
    }

    let data = config.data.clone();
    let installs = blocking(move || {
        let db = write_batch(&data, &renames, &mut installs)?;
        db.conn.execute_batch("COMMIT")?;
        for item in &mut installs {
            item.path.disable_cleanup(true);
        }
        Ok(installs)
    })
    .await?;

    for item in &installs {
        if let Some(path) = &item.obsolete {
            discard(config.plugins.join(path));
        }
        if let Some(old) = item.old.as_ref().filter(|_| !item.save_current) {
            discard(config.plugins.join(&old.executable));
        }
        let plugin = &item.installed;
        log::info!(
            "已安装 {} version={} source={}",
            plugin.info.id,
            plugin.info.version,
            plugin.origin.kind()
        );
    }
    let mut result = Ok(());
    for item in installs {
        let info = &item.installed.info;
        if let Err(error) = item
            .hook(config, Hook::PostInstall, Hook::PostUpgrade)
            .await
            .with_context(|| {
                let message = format!("{} {} 已安装，后置钩子未完成", info.id, info.version);
                if item.save_current {
                    format!("{message}。可用 dm rollback {} 恢复上一版程序", info.id)
                } else {
                    message
                }
            })
        {
            result = result.and(Err(error));
        }
    }
    result
}

pub fn rollback(config: &Config, selector: &str) -> Result<()> {
    let mut db = Catalog::open(&config.data)?;
    let current = db.select_installed(selector)?;
    let id = &current.info.id;
    let _lock = hooks::lock(&config.data, id)?;
    let tx = db.conn.transaction()?;
    let mut previous = crate::catalog::take_previous(&tx, id)?
        .with_context(|| format!("{id} 没有可回退的上一版程序"))?;
    let path = config.plugins.join(&previous.executable);
    require_program(
        &path,
        format_args!("找不到 {id} 的上一版程序 {}", path.display()),
    )?;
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
    outln!(
        "已回退 {id} {} → {}",
        current.info.version,
        previous.info.version
    )?;
    Ok(())
}

pub fn command_prefix(home: Option<&Path>) -> String {
    match home {
        Some(path) => format!("dm --home {}", shell_path(path)),
        None => "dm".to_owned(),
    }
}

pub fn print_example(config: &Config, info: &PluginInfo, home: Option<&Path>) -> Result<()> {
    let prefix = command_prefix(home);
    // Resolve the current name just as dispatch would, including any concurrent rename.
    match Catalog::read(&config.data).and_then(|db| db.resolve_command(&info.id)) {
        Ok(Some(installed)) => {
            let example =
                installed.info.capabilities.example.as_deref().or_else(|| {
                    crate::discovery::default_example(&info.id, &installed.origin.source)
                });
            if let Some(example) = example {
                outln!(
                    "用法示例：{prefix} {} {example}",
                    installed.info.command_name()
                )?;
            } else {
                outln!(
                    "查看插件详情：{prefix} show {}",
                    installed.info.command_name()
                )?;
            }
            return Ok(());
        }
        Ok(None) => return Ok(()),
        Err(err) => {
            crate::diagnostics::warn(err.context(format!("暂无法显示 {} 的示例命令", info.id)))
        }
    }
    outln!("查看插件详情：{prefix} show {}", info.id)?;
    Ok(())
}

// Quote a displayed path for the supported Unix shells or for PowerShell on Windows.
fn shell_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    #[cfg(unix)]
    let quoted = path.replace('\'', "'\\''");
    #[cfg(not(unix))]
    let quoted = {
        let mut escaped = String::with_capacity(path.len());
        for ch in path.chars() {
            // PowerShell also treats the four typographic single quotes as delimiters.
            if matches!(ch, '\'' | '‘'..='‛') {
                escaped.push(ch);
            }
            escaped.push(ch);
        }
        escaped
    };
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
        crate::diagnostics::warn(
            anyhow::Error::from(e).context(format!("旧程序 {} 清理失败", path.display())),
        );
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn displayed_home_doubles_powershell_quote_characters() {
        let home = Path::new(r"C:\用户\O’Connor's CLI");
        assert_eq!(
            command_prefix(Some(home)),
            r"dm --home 'C:\用户\O’’Connor''s CLI'"
        );
    }
}
