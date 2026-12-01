mod builtin;
mod catalog;
mod config;
mod install;
mod updates;

use anyhow::{Context, Result, ensure};
use catalog::{Catalog, GitBuild};
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use config::{Config, Level};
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
    /// 列出插件、版本和来源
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
        /// 替换已有插件
        #[arg(long)]
        replace: bool,
    },
    /// 刷新所有插件来源的版本索引
    #[command(visible_alias = "up")]
    Update,
    /// 升级有更新的插件，可指定多个 ID
    Upgrade {
        #[arg(value_name = "ID")]
        ids: Vec<String>,
        /// 预览将要升级的插件
        #[arg(short = 'n', long)]
        dry_run: bool,
    },
    /// 显示配置文件、插件目录和日志位置
    Config,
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
    let matches = Cli::command().get_matches();
    let name = matches.subcommand_name().unwrap_or("list");
    let cli = Cli::from_arg_matches(&matches)?;
    let config = Config::load(&home(cli.home)?)?;
    let result = execute(&config, cli.command.unwrap_or(Action::List));
    match &result {
        Ok(()) => config.record(Level::Info, &format!("{name} 成功")),
        Err(e) => config.record(Level::Error, &format!("{name} 失败：{e:#}")),
    }
    result
}

fn execute(config: &Config, action: Action) -> Result<()> {
    let dir = config.plugins.as_path();
    let load = || Catalog::load(dir);
    match action {
        Action::Config => {
            println!(
                "配置文件  {}\n插件目录  {}\n日志文件  {}\n日志级别  {:?}",
                config.path.display(),
                dir.display(),
                config.log_path.display(),
                config.level
            );
        }
        Action::Update => updates::process(config, &[], updates::Operation::Update)?,
        Action::Upgrade { ids, dry_run } => {
            updates::process(config, &ids, updates::Operation::Upgrade { dry_run })?
        }
        Action::Install {
            file,
            github,
            rev,
            package,
            bin,
            replace,
        } => {
            let id = if let Some(repo) = github {
                let url = install::github_url(&repo)?;
                let revision = match &rev {
                    Some(r) => r.clone(),
                    None => install::head(&url)?,
                };
                let build = GitBuild {
                    revision,
                    package,
                    bin,
                };
                let source = rev.map_or_else(|| url.clone(), |rev| format!("{url}@{rev}"));
                install::build_github(dir, &url, &build)?.publish(
                    dir,
                    source,
                    Some(build),
                    replace,
                    None,
                )?
            } else {
                let file = file.context("需要插件文件或 --github")?.canonicalize()?;
                install::Candidate::prepare(dir, &file)?.publish(
                    dir,
                    file.display().to_string(),
                    None,
                    replace,
                    None,
                )?
            };
            println!("已安装 {id}");
            config.record(Level::Info, &format!("已安装 {id}"));
        }
        Action::Remove { id } => {
            install::remove(dir, &id)?;
            config.record(Level::Info, &format!("已移除 {id}"));
            println!("已移除 {id}");
        }
        Action::List => {
            let store = load()?;
            println!("ID\t来源\t版本\t名称\t说明");
            let items = builtin::PLUGINS
                .iter()
                .map(|p| (p.info(), "内置"))
                .chain(store.custom.values().map(|p| (p.info.clone(), "自定义")));
            for (p, source) in items {
                println!(
                    "{}\t{source}\t{}\t{}\t{}",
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
