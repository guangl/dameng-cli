mod catalog;
mod cli;
mod commands;
mod completion;
mod config;
mod discovery;
mod dispatch;
mod hooks;
mod install;
mod logging;
mod release;
mod transfer;
mod updates;

use std::time::Instant;

use anyhow::{Context, Result};
use clap::{CommandFactory, FromArgMatches};
use cli::Cli;
use config::Config;

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .context("后台任务中断")?
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    clap_complete::CompleteEnv::with_factory(Cli::command)
        .var("DM_COMPLETE")
        .complete();
    let matches = Cli::command().get_matches();
    let name = matches.subcommand_name().unwrap_or("list");
    let cli = Cli::from_arg_matches(&matches)?;
    let mut config = Config::load(cli.home.clone())?;
    if let Some(level) = cli.log_level {
        config.level = level;
    }
    logging::init(&config.log_path, config.level)?;
    let start = Instant::now();
    log::debug!("{name} 开始");
    let result = match cli.command {
        Some(action) => commands::execute(config, action, cli.home).await,
        None => commands::overview(&config, cli.home.as_deref()),
    };
    let elapsed = start.elapsed().as_millis();
    match &result {
        Ok(()) => log::info!("{name} 成功 elapsed_ms={elapsed}"),
        Err(e) => log::error!("{name} 失败 elapsed_ms={elapsed}：{e:#}"),
    }
    result
}
