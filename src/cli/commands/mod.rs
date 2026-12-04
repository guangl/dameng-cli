mod inspect;
mod packages;

use std::path::Path;

use anyhow::{Context, Result};

use crate::catalog::Catalog;
use crate::cli::Action;
use crate::plugins::{discovery, dispatch, install, updates};
use crate::runtime::blocking;
use crate::runtime::config::Config;
use crate::runtime::diagnostics::outln;
use crate::transfer;

pub use inspect::overview;

pub async fn execute(config: Config, action: Action, home: Option<&Path>) -> Result<()> {
    match action {
        Action::Plugin(words) => {
            let (name, args) = words.split_first().context("缺少插件名")?;
            let name = name.to_str().context("插件名需要 UTF-8")?;
            dispatch::run(&config, name, args, home)
        }
        Action::Run { command, args } => dispatch::run(&config, &command, &args, home),
        Action::Rename { selector, name, .. } => {
            let command = blocking(move || {
                Catalog::open(&config.data)?.rename_command(
                    &config.data,
                    &selector,
                    name.as_deref(),
                )
            })
            .await?;
            outln!("{command}")
        }
        Action::Config { path } => inspect::config(&config, path),
        Action::Export {
            destination,
            bundle,
            target,
            plugins,
            manager,
        } => match target {
            Some(target) => {
                transfer::release_bundle(
                    &config,
                    &destination,
                    &target,
                    plugins,
                    manager.as_deref(),
                )
                .await
            }
            None => blocking(move || transfer::export(&config, &destination, bundle)).await,
        },
        Action::Restore {
            manifest,
            files_dir,
            replace,
        } => {
            let input = transfer::RestoreInput::Manifest {
                path: &manifest,
                files: files_dir.as_deref(),
            };
            transfer::restore(&config, input, replace, home).await
        }
        Action::Download {
            release,
            tag,
            target,
            output,
        } => packages::download(&config, &release, tag.as_deref(), &target, &output).await,
        Action::Update => updates::process(&config, Vec::new(), updates::Operation::Update).await,
        Action::Upgrade { ids, dry_run } => {
            updates::process(&config, ids, updates::Operation::Upgrade { dry_run }).await
        }
        Action::Install(args) => packages::install(&config, args, home).await,
        Action::Rollback { selector } => {
            blocking(move || install::rollback(&config, &selector)).await
        }
        Action::Remove { selector } => {
            let id = install::remove(&config, &selector).await?;
            log::info!("已移除 {id}");
            outln!("已移除 {id}")
        }
        Action::Search { keywords } => {
            let items = Catalog::list_if_present(&config.data)?;
            discovery::search(&keywords, &items, &discovery::command_prefix(home))
        }
        Action::List => blocking(move || inspect::list(&config)).await,
        Action::Show {
            selector,
            path,
            format,
        } => blocking(move || inspect::show(&config, &selector, path, format)).await,
    }
}
