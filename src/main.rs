mod catalog;

use anyhow::{Context, Result, ensure};
use catalog::{Catalog, Plugin};
use clap::{Parser, Subcommand};
use std::{env, fs, path::PathBuf, process::Command};

#[derive(Parser)]
#[command(version, about = "达梦数据库 SQL 插件管理器")]
struct Cli {
    /// 插件管理目录（也可设置 DAMENG_CLI_HOME）
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// 列出插件、来源、用途和启用状态
    List,
    /// 导出可编辑的 TOML 插件定义
    Show { id: String },
    /// 输出已启用插件的 SQL
    Sql { id: String },
    /// 使用本机 disql 客户端运行已启用的插件
    Run {
        id: String,
        /// DIsql 登录目标，例如 REPORT@dmsvc，密码由客户端提示输入
        #[arg(long)]
        login: String,
    },
    /// 安装本地 TOML 插件
    Install {
        file: PathBuf,
        /// 更新已有自定义插件并保留启用状态
        #[arg(long)]
        replace: bool,
    },
    /// 启用插件
    Enable { id: String },
    /// 停用插件
    Disable { id: String },
    /// 移除已安装的自定义插件
    Remove { id: String },
}

fn home(explicit: Option<PathBuf>) -> Result<PathBuf> {
    let dir = explicit
        .or_else(|| env::var_os("DAMENG_CLI_HOME").map(PathBuf::from))
        .or_else(|| env::var_os("XDG_CONFIG_HOME").map(|p| PathBuf::from(p).join("dameng_cli")))
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".config/dameng_cli")))
        .context("请通过 --home 指定插件管理目录")?;
    ensure!(!dir.as_os_str().is_empty(), "插件管理目录不能为空");
    Ok(dir)
}

fn run_plugin(plugin: &Plugin, login: &str) -> Result<()> {
    // A relative script name also works when the system temp path contains spaces.
    let scratch = tempfile::tempdir()?;
    let script = format!(
        "WHENEVER SQLERROR EXIT 1 ROLLBACK\n{}\nEXIT SUCCESS\n",
        plugin.sql.trim_end()
    );
    fs::write(scratch.path().join("plugin.sql"), script)?;
    let status = Command::new("disql")
        .args(["-L", login, "@plugin.sql"])
        .current_dir(scratch.path())
        .status()
        .context("无法启动 disql，请确认达梦客户端已安装且在 PATH 中")?;
    ensure!(status.success(), "disql 执行失败（{status}）");
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let dir = home(cli.home)?;
    let load = || Catalog::load(&dir.join("catalog.toml"));
    match cli.command.unwrap_or(Action::List) {
        Action::Install { file, replace } => {
            let text = fs::read_to_string(&file)
                .with_context(|| format!("无法读取 {}", file.display()))?;
            let plugin: Plugin = toml::from_str(&text)
                .with_context(|| format!("无效的插件文件 {}", file.display()))?;
            let id = plugin.id.clone();
            catalog::update(&dir, |catalog| catalog.install(plugin, replace))?;
            println!("已安装 {id}");
        }
        Action::Enable { id } => {
            catalog::update(&dir, |catalog| catalog.set_enabled(&id, true))?;
            println!("已启用 {id}");
        }
        Action::Disable { id } => {
            catalog::update(&dir, |catalog| catalog.set_enabled(&id, false))?;
            println!("已停用 {id}");
        }
        Action::Remove { id } => {
            catalog::update(&dir, |catalog| catalog.remove(&id))?;
            println!("已移除 {id}");
        }
        Action::List => {
            let catalog = load()?;
            println!("ID\t来源\t状态\t名称\t说明");
            for plugin in catalog.list() {
                let source = if catalog.is_builtin(&plugin.id) {
                    "内置"
                } else {
                    "自定义"
                };
                let status = if catalog.enabled(&plugin.id) {
                    "启用"
                } else {
                    "停用"
                };
                println!(
                    "{}\t{source}\t{status}\t{}\t{}",
                    plugin.id, plugin.name, plugin.description
                );
            }
        }
        Action::Show { id } => print!("{}", toml::to_string_pretty(load()?.get(&id)?)?),
        Action::Sql { id } => println!("{}", load()?.active(&id)?.sql.trim_end()),
        Action::Run { id, login } => run_plugin(load()?.active(&id)?, &login)?,
    }
    Ok(())
}
