mod builtin;
mod catalog;
mod install;

use anyhow::{Context, Result, ensure};
use catalog::Catalog;
use clap::{Parser, Subcommand};
use std::{env, path::PathBuf};

#[derive(Parser)]
#[command(version, about = "达梦数据库 Rust 插件管理器")]
struct Cli {
    /// 插件管理目录（也可设置 DAMENG_CLI_HOME）
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// 列出插件、版本、来源和状态
    List,
    /// 查看插件元数据
    Show { id: String },
    /// 安装本地可执行文件，或从 GitHub 编译安装
    Install {
        #[arg(required_unless_present = "github", conflicts_with = "github")]
        file: Option<PathBuf>,
        /// GitHub 仓库 OWNER/REPO 或 HTTPS 地址
        #[arg(long)]
        github: Option<String>,
        /// 指定 Git 提交
        #[arg(long, requires = "github")]
        rev: Option<String>,
        /// 从 Cargo 工作区选择包
        #[arg(long, requires = "github")]
        package: Option<String>,
        /// 选择要安装的 Cargo 二进制目标
        #[arg(long, requires = "github")]
        bin: Option<String>,
        /// 更新已有插件并保留启用状态
        #[arg(long)]
        replace: bool,
    },
    /// 启用插件
    Enable { id: String },
    /// 停用插件
    Disable { id: String },
    /// 卸载自定义插件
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

fn main() -> Result<()> {
    let cli = Cli::parse();
    let dir = home(cli.home)?;
    let load = || Catalog::load(&dir);
    match cli.command.unwrap_or(Action::List) {
        Action::Install {
            file,
            github,
            rev,
            package,
            bin,
            replace,
        } => {
            let id = if let Some(repo) = github {
                install::from_github(
                    &dir,
                    &repo,
                    rev.as_deref(),
                    package.as_deref(),
                    bin.as_deref(),
                    replace,
                )?
            } else {
                let file = file.context("需要插件文件或 --github")?.canonicalize()?;
                install::install(&dir, &file, file.display().to_string(), replace)?
            };
            println!("已安装 {id}");
        }
        Action::Enable { id } => {
            catalog::update(&dir, |store| {
                store.info(&id)?;
                store.disabled.remove(&id);
                Ok(())
            })?;
            println!("已启用 {id}");
        }
        Action::Disable { id } => {
            catalog::update(&dir, |store| {
                store.info(&id)?;
                store.disabled.insert(id.clone());
                Ok(())
            })?;
            println!("已停用 {id}");
        }
        Action::Remove { id } => {
            install::remove(&dir, &id)?;
            println!("已移除 {id}");
        }
        Action::List => {
            let store = load()?;
            println!("ID\t来源\t状态\t版本\t名称\t说明");
            let items = builtin::PLUGINS
                .iter()
                .map(|p| (p.info(), "内置"))
                .chain(store.custom.values().map(|p| (p.info.clone(), "自定义")));
            for (p, source) in items {
                let state = if store.disabled.contains(&p.id) {
                    "停用"
                } else {
                    "启用"
                };
                println!(
                    "{}\t{source}\t{state}\t{}\t{}\t{}",
                    p.id, p.version, p.name, p.description
                );
            }
        }
        Action::Show { id } => {
            let store = load()?;
            print!("{}", toml::to_string_pretty(&store.info(&id)?)?);
            if let Some(plugin) = store.custom.get(&id) {
                println!("source = {}", toml::Value::String(plugin.source.clone()));
            }
        }
    }
    Ok(())
}
