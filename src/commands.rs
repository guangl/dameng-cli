use crate::catalog::{self, Catalog, GitBuild, Source};
use crate::cli::{Action, ConfigPath, InfoFormat};
use crate::config::Config;
use crate::diagnostics::outln;
use crate::{blocking, discovery, dispatch, install, release, transfer, updates};
use anyhow::{Context, Result, ensure};

pub fn overview(config: &Config, home: Option<&std::path::Path>) -> Result<()> {
    let items = Catalog::read(&config.data)?.list()?;
    let prefix = install::command_prefix(home);
    if items.is_empty() {
        discovery::print_first_install(&prefix)?;
        return Ok(());
    }
    let mut names = std::collections::BTreeMap::new();
    for (info, _) in &items {
        *names.entry(info.command_name()).or_insert(0) += 1;
    }
    for (info, _) in &items {
        let name = info.command_name();
        if names[name] > 1 || catalog::is_builtin(name) {
            outln!(
                "{}\t{}（执行名 {name} 重名，可用 {prefix} rename 改名）",
                info.id,
                info.description
            )?;
        } else {
            outln!("{prefix} {name}\t{}", info.description)?;
        }
    }
    Ok(())
}

pub async fn execute(
    config: Config,
    action: Action,
    home: Option<std::path::PathBuf>,
) -> Result<()> {
    match action {
        Action::Plugin(words) => {
            let (name, args) = words.split_first().context("缺少插件名")?;
            let name = name.to_str().context("插件名需要 UTF-8")?;
            dispatch::run(&config, name, args, home.as_deref())?;
        }
        Action::Run { command, args } => dispatch::run(&config, &command, &args, home.as_deref())?,
        Action::Rename { selector, name, .. } => {
            let command = blocking(move || {
                Catalog::open(&config.data)?.rename_command(
                    &config.data,
                    &selector,
                    name.as_deref(),
                )
            })
            .await?;
            outln!("{command}")?;
        }
        Action::Config { path: Some(path) } => {
            let path = match path {
                ConfigPath::Config => &config.path,
                ConfigPath::Plugins => &config.plugins,
                ConfigPath::Data => &config.data,
                ConfigPath::Log => &config.log_path,
            };
            outln!("{}", path.display())?;
        }
        Action::Config { path: None } => {
            outln!(
                "配置文件  {}\n插件目录  {}\n数据目录  {}\n插件数据库  {}\n日志文件  {}\n日志级别  {:?}",
                config.path.display(),
                config.plugins.display(),
                config.data.display(),
                config.data.join(catalog::DATABASE).display(),
                config.log_path.display(),
                config.level
            )?;
        }
        Action::Export {
            destination,
            bundle,
            target,
            plugins,
            manager,
        } => {
            if let Some(target) = target {
                transfer::release_bundle(
                    &config,
                    &destination,
                    &target,
                    plugins,
                    manager.as_deref(),
                )
                .await?;
            } else {
                blocking(move || transfer::export(&config, &destination, bundle)).await?;
            }
        }
        Action::Restore {
            manifest,
            files_dir,
            replace,
        } => {
            transfer::restore(
                &config,
                &manifest,
                false,
                files_dir.as_deref(),
                replace,
                home.as_deref(),
            )
            .await?
        }
        Action::Download {
            release: repo,
            tag,
            target,
            output,
        } => {
            let repo = if repo.starts_with('@') || !repo.contains('/') {
                let db = Catalog::read(&config.data)?;
                let installed = if repo.starts_with('@') {
                    db.installed(&repo)?
                } else {
                    Some(db.select_installed(&repo)?)
                };
                match installed {
                    Some(plugin) if plugin.origin.source.starts_with("https://github.com/") => {
                        plugin.origin.source.split('@').next().unwrap().to_owned()
                    }
                    Some(plugin) => release::repo_for_id(&plugin.info.id)?.to_owned(),
                    None => release::repo_for_id(&repo)?.to_owned(),
                }
            } else {
                repo
            };
            let tmp = tempfile::NamedTempFile::new_in(transfer::parent(&output))?;
            release::lookup(&repo, tag.as_deref())
                .await?
                .download(&repo, &target, tmp.path())
                .await?;
            tmp.persist_noclobber(&output)?;
            outln!("已下载 {}", output.display())?;
        }
        Action::Update => updates::process(&config, Vec::new(), updates::Operation::Update).await?,
        Action::Upgrade { ids, dry_run } => {
            updates::process(&config, ids, updates::Operation::Upgrade { dry_run }).await?
        }
        Action::Install {
            file,
            github,
            release,
            tag,
            offline,
            local_command,
            rev,
            package,
            bin,
            replace,
        } => {
            if let Some(path) = offline {
                return transfer::restore(&config, &path, true, None, replace, home.as_deref())
                    .await;
            }
            let requested_id = file
                .as_deref()
                .map(discovery::install_id)
                .transpose()?
                .flatten();
            let (mut candidate, origin) = if let Some(id) = requested_id {
                let repo = release::repo_for_id(id)?;
                let (candidate, origin) =
                    release::prepare(&config.plugins, repo, tag.as_deref(), None).await?;
                ensure!(
                    candidate.info.id == id,
                    "请求安装 {id}，但 {repo} 发布的插件 ID 为 {}",
                    candidate.info.id
                );
                (candidate, origin)
            } else if let Some(repo) = release {
                release::prepare(&config.plugins, &repo, tag.as_deref(), None).await?
            } else if let Some(repo) = github {
                let url = install::github_url(&repo)?;
                let revision = match &rev {
                    Some(r) => r.clone(),
                    None => install::head(&url).await?,
                };
                let build = GitBuild {
                    revision,
                    package,
                    bin,
                };
                let source = rev.map_or_else(|| url.clone(), |rev| format!("{url}@{rev}"));
                (
                    install::build_github(&config.plugins, &url, &build).await?,
                    Source {
                        source,
                        build: Some(build),
                        release_tag: None,
                    },
                )
            } else {
                let input = file.context("需要插件文件或 --github")?;
                ensure!(
                    tag.is_none(),
                    "{} 按本地路径处理，无法使用 --tag。要安装指定 Release，请使用完整插件 ID 或 --release OWNER/REPO",
                    input.display()
                );
                let file = input.canonicalize().with_context(|| {
                    format!(
                        "无法打开本地文件 {}。用 dm search 查看可安装的插件",
                        input.display()
                    )
                })?;
                (
                    install::Candidate::prepare(&config.plugins, &file).await?,
                    Source::file(&file)?,
                )
            };
            candidate.info.local_command = local_command;
            let info = candidate
                .publish(&config, origin, install::Publish::Install { replace })
                .await?;
            outln!("已安装 {}", info.id)?;
            install::print_example(&config, &info, home.as_deref())?;
        }
        Action::Rollback { selector } => {
            blocking(move || install::rollback(&config, &selector)).await?
        }
        Action::Remove { selector } => {
            let id = install::remove(&config, &selector).await?;
            log::info!("已移除 {id}");
            outln!("已移除 {id}")?;
        }
        Action::Search { keywords } => {
            let items = Catalog::list_if_present(&config.data)?;
            discovery::search(&keywords, &items, &install::command_prefix(home.as_deref()))?;
        }
        Action::List => {
            use std::io::{self, IsTerminal};
            let items = blocking(move || Catalog::read(&config.data)?.list()).await?;
            outln!("ID\t来源\t版本\t名称\t说明\t命令")?;
            if items.is_empty() && io::stdout().is_terminal() && io::stderr().is_terminal() {
                discovery::print_getting_started();
            }
            for (p, origin) in items {
                outln!(
                    "{}\t{origin}\t{}\t{}\t{}\t{}",
                    p.id,
                    p.version,
                    p.name,
                    p.description,
                    p.command_name()
                )?;
            }
        }
        Action::Show {
            selector,
            path: true,
            ..
        } => {
            let path = blocking(move || {
                let db = Catalog::read(&config.data)?;
                let installed = db.select_installed(&selector)?;
                let id = &installed.info.id;
                let path = config.plugins.join(installed.executable);
                install::require_program(
                    &path,
                    format_args!("找不到 {id} 的可执行文件 {}", path.display()),
                )?;
                Ok(path)
            })
            .await?;
            outln!("{}", path.display())?;
        }
        Action::Show {
            selector,
            path: false,
            format,
        } => {
            let plugin = Catalog::read(&config.data)?.select_installed(&selector)?;
            let mut info = toml::Table::try_from(&plugin.info)?;
            if let Some(name) = plugin.info.local_command {
                info.insert("local_command".into(), name.into());
            }
            info.insert("source".into(), plugin.origin.source.into());
            if let Some(tag) = plugin.origin.release_tag {
                info.insert("release_tag".into(), tag.into());
            }
            match format {
                InfoFormat::Toml => {
                    crate::diagnostics::output(format_args!("{}", toml::to_string_pretty(&info)?))?
                }
                InfoFormat::Json => outln!("{}", serde_json::to_string_pretty(&info)?)?,
            }
        }
    }
    Ok(())
}
