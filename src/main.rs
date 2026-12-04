mod catalog;
mod cli;
mod plugins;
mod runtime;
mod sources;
mod transfer;

use std::process::ExitCode;
use std::time::Instant;

use anyhow::Result;
use clap::{CommandFactory, FromArgMatches};
use cli::{Cli, commands, completion};
use runtime::{config::Config, diagnostics, logging};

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
