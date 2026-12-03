mod catalog;
mod checksum;
mod cli;
mod commands;
mod completion;
mod config;
mod diagnostics;
mod discovery;
mod dispatch;
mod github;
mod hooks;
mod install;
mod logging;
mod release;
mod transfer;
mod updates;

use std::process::ExitCode;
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
async fn main() -> ExitCode {
    clap_complete::CompleteEnv::with_factory(Cli::command)
        .var("DM_COMPLETE")
        .shells(completion::shells())
        .complete();
    let matches = Cli::command().get_matches();
    let name = matches.subcommand_name().unwrap_or("list");
    let start = Instant::now();
    let result = run(&matches, name).await;
    let elapsed = start.elapsed().as_millis();
    match result {
        Ok(()) => {
            log::info!("{name} 成功 elapsed_ms={elapsed}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            let message = diagnostics::describe(&error);
            log::error!("{name} 失败 elapsed_ms={elapsed}：{message}");
            diagnostics::stderr(format_args!("Error: {message}"));
            if error.is::<diagnostics::StdoutFailure>() {
                ExitCode::from(101)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

async fn run(matches: &clap::ArgMatches, name: &str) -> Result<()> {
    let cli = Cli::from_arg_matches(matches)?;
    let mut config = Config::load(cli.home.clone())?;
    if let Some(level) = cli.log_level {
        config.level = level;
    }
    logging::init(&config.log_path, config.level)?;
    log::debug!("{name} 开始");
    match cli.command {
        Some(action) => commands::execute(config, action, cli.home.as_deref()).await,
        None => commands::overview(&config, cli.home.as_deref()),
    }
}
