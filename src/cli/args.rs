use std::ffi::OsString;
use std::path::PathBuf;

use crate::cli::completion;
use crate::sources::release;
use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Parser, Subcommand, ValueEnum};
use clap_complete::engine::{ArgValueCandidates, ArgValueCompleter, SubcommandCandidates};
use log::LevelFilter;

fn log_level_parser() -> impl TypedValueParser<Value = LevelFilter> {
    PossibleValuesParser::new(["off", "error", "warn", "info", "debug", "trace"])
        .try_map(|s| s.parse::<LevelFilter>())
}

#[derive(Parser)]
#[command(
    name = "dm",
    add = SubcommandCandidates::new(completion::runnable),
    version,
    about = "达梦数据库 Rust 插件管理器",
    after_help = "运行插件：dm <命令名> [参数...]。未声明 command 时使用 dm <插件名> [参数...]。执行名冲突时，请先用 dm rename <完整 ID> <新命令名> 改名。"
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
    /// 按插件命令名或完整 ID 运行，其余参数传给插件
    #[command(override_usage = "dm run [OPTIONS] <COMMAND> [ARGS]...")]
    Run {
        #[arg(value_name = "COMMAND", required = true, num_args = 1.., trailing_var_arg = true,
              add = ArgValueCandidates::new(completion::runnable))]
        words: Vec<OsString>,
    },
    #[command(external_subcommand)]
    Plugin(Vec<OsString>),
    /// 列出插件、版本和来源
    List,
    /// 按用途或名称搜索随 dm 提供的插件目录，省略关键词显示全部
    Search { keywords: Vec<String> },
    /// 设置插件在本机的执行命令名，或恢复插件声明的命令名
    Rename {
        #[arg(add = ArgValueCandidates::new(completion::installed))]
        selector: String,
        #[arg(required_unless_present = "reset")]
        name: Option<String>,
        #[arg(long, conflicts_with = "name")]
        reset: bool,
    },
    /// 查看插件元数据
    Show {
        /// 本机执行名或完整 ID
        #[arg(add = ArgValueCandidates::new(completion::installed))]
        selector: String,
        /// 仅输出当前已安装自定义插件的可执行文件路径
        #[arg(long)]
        path: bool,
        /// 插件详情的输出格式
        #[arg(long, value_enum, default_value = "toml", conflicts_with = "path")]
        format: InfoFormat,
    },
    /// 从插件目录、本地文件、GitHub 或离线包安装
    #[command(after_help = crate::plugins::discovery::source_install_help(), group(clap::ArgGroup::new("input").required(true).args(["file","github","release","offline"])))]
    Install(InstallArgs),
    /// 导出插件清单或包含管理器和全部已安装程序的离线包
    Export {
        destination: PathBuf,
        #[arg(long)]
        bundle: bool,
        /// 准备指定平台的 Release 离线包，默认包含全部已安装插件
        #[arg(long, requires = "bundle")]
        target: Option<String>,
        /// 选择已安装插件的短名或完整 ID，可重复指定；未安装的插件从最新 Release 获取
        #[arg(long = "plugin", value_name = "SELECTOR", requires = "target", add = ArgValueCandidates::new(completion::installed))]
        plugins: Vec<String>,
        /// 使用自行提供的目标平台 dm 程序
        #[arg(long, value_name = "FILE", requires = "target")]
        manager: Option<PathBuf>,
    },
    /// 按清单恢复安装来源和版本
    Restore {
        manifest: PathBuf,
        /// 为本地来源提供按 @作者名/插件名 排列的可执行文件
        #[arg(long)]
        files_dir: Option<PathBuf>,
        #[arg(long)]
        replace: bool,
    },
    /// 下载并校验指定平台的 Release 插件，供离线安装
    Download {
        /// 仓库、完整插件 ID 或已安装插件的本机执行名
        #[arg(long, add = ArgValueCandidates::new(completion::installed))]
        release: String,
        /// 下载指定的 Release 标签，默认使用最新发布
        #[arg(long)]
        tag: Option<String>,
        #[arg(long, default_value = release::TARGET)]
        target: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// 刷新所有插件来源的版本索引
    #[command(visible_alias = "up")]
    Update,
    /// 升级有更新的插件，可指定多个本机执行名或完整 ID
    Upgrade {
        #[arg(value_name = "SELECTOR", add = ArgValueCandidates::new(completion::installed))]
        ids: Vec<String>,
        /// 预览将要升级的插件
        #[arg(short = 'n', long)]
        dry_run: bool,
    },
    /// 回退到上一次替换前的插件程序和来源
    ///
    /// 保留当前本地执行名。回退只切换程序，插件数据需要按插件说明恢复。
    Rollback {
        #[arg(add = ArgValueCandidates::new(completion::installed))]
        selector: String,
    },
    /// 显示配置文件、插件目录、数据目录和日志位置
    Config {
        /// 仅输出指定路径
        #[arg(long, value_enum)]
        path: Option<ConfigPath>,
    },
    /// 卸载自定义插件
    Remove {
        /// 本机执行名或完整 ID
        #[arg(add = ArgValueCandidates::new(completion::installed))]
        selector: String,
    },
}

#[derive(clap::Args)]
pub struct InstallArgs {
    /// 本地文件路径、目录短名或 @作者名/插件名（同名本地文件优先于短名）
    #[arg(value_name = "FILE_OR_PLUGIN", add = ArgValueCompleter::new(completion::install))]
    pub file: Option<PathBuf>,
    /// GitHub 仓库 OWNER/REPO 或 HTTPS 地址
    #[arg(long)]
    pub github: Option<String>,
    /// 从公开 GitHub Release 安装本机的预编译插件
    #[arg(long)]
    pub release: Option<String>,
    /// 安装指定的 Release 标签，后续 upgrade 仍跟踪最新发布
    #[arg(long, conflicts_with_all = ["github", "offline"])]
    pub tag: Option<String>,
    /// 从离线包目录安装管理器中登记的插件
    #[arg(long)]
    pub offline: Option<PathBuf>,
    /// 指定 Git 提交
    #[arg(long, requires = "github")]
    pub rev: Option<String>,
    /// 从 Cargo 工作区选择包
    #[arg(long, requires = "github")]
    pub package: Option<String>,
    /// 选择要安装的 Cargo 二进制目标
    #[arg(long, requires = "github")]
    pub bin: Option<String>,
    /// 指定此插件在本机的执行命令名
    #[arg(long = "as", value_name = "COMMAND", conflicts_with = "offline")]
    pub local_command: Option<String>,
    /// 替换已有插件
    #[arg(long)]
    pub replace: bool,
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
