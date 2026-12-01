use std::ffi::OsString;
use std::path::PathBuf;

use crate::release;
use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Parser, Subcommand, ValueEnum};
use log::LevelFilter;

fn log_level_parser() -> impl TypedValueParser<Value = LevelFilter> {
    PossibleValuesParser::new(["off", "error", "warn", "info", "debug", "trace"])
        .try_map(|s| s.parse::<LevelFilter>())
}

#[derive(Parser)]
#[command(
    name = "dm",
    version,
    about = "达梦数据库 Rust 插件管理器",
    after_help = "运行插件：dm <插件名> [参数...]。与内置命令重名时使用 dm run <ID>。"
)]
pub struct Cli {
    /// 插件管理目录（也可设置 DAMENG_CLI_HOME）
    #[arg(long, global = true)]
    pub home: Option<PathBuf>,
    /// 本次命令的文件日志级别
    #[arg(long, global = true, value_parser = log_level_parser())]
    pub log_level: Option<log::LevelFilter>,
    #[command(subcommand)]
    pub command: Option<Action>,
}

#[derive(Subcommand)]
pub enum Action {
    /// 按完整 ID 运行插件，其余参数传给插件
    #[command(disable_help_flag = true)]
    Run {
        id: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<OsString>,
    },
    #[command(external_subcommand)]
    Plugin(Vec<OsString>),
    /// 列出插件、版本和来源
    List,
    /// 查看插件元数据
    Show {
        id: String,
        /// 仅输出当前已安装自定义插件的可执行文件路径
        #[arg(long)]
        path: bool,
        /// 插件详情的输出格式
        #[arg(long, value_enum, default_value = "toml", conflicts_with = "path")]
        format: InfoFormat,
    },
    /// 安装本地可执行文件，或从 GitHub 编译安装
    #[command(group(clap::ArgGroup::new("input").required(true).args(["file","github","release","offline"])))]
    Install {
        /// 本地插件程序
        file: Option<PathBuf>,
        /// GitHub 仓库 OWNER/REPO 或 HTTPS 地址
        #[arg(long)]
        github: Option<String>,
        /// 从公开 GitHub Release 安装本机的预编译插件
        #[arg(long)]
        release: Option<String>,
        /// 从离线包目录安装管理器中登记的插件
        #[arg(long)]
        offline: Option<PathBuf>,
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
    /// 导出插件清单或包含管理器和全部已安装程序的离线包
    Export {
        destination: PathBuf,
        #[arg(long)]
        bundle: bool,
    },
    /// 按清单恢复安装来源和版本
    Restore {
        manifest: PathBuf,
        /// 为本地来源提供按插件 ID 命名的可执行文件
        #[arg(long)]
        files_dir: Option<PathBuf>,
        #[arg(long)]
        replace: bool,
    },
    /// 下载并校验指定平台的 Release 插件，供离线安装
    Download {
        #[arg(long)]
        release: String,
        #[arg(long, default_value = release::TARGET)]
        target: String,
        #[arg(long)]
        output: PathBuf,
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
    /// 显示配置文件、插件目录、数据目录和日志位置
    Config {
        /// 仅输出指定路径
        #[arg(long, value_enum)]
        path: Option<ConfigPath>,
    },
    /// 卸载自定义插件
    Remove { id: String },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum InfoFormat {
    Toml,
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ConfigPath {
    Config,
    Plugins,
    Data,
    Log,
}
