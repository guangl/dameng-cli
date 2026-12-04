use std::path::Path;

use anyhow::{Context, Result, ensure};

use crate::catalog::{Catalog, Source};
use crate::cli::InstallArgs;
use crate::plugins::discovery;
use crate::plugins::install::{Candidate, Publish};
use crate::runtime::config::Config;
use crate::runtime::diagnostics::outln;
use crate::sources::{github, release};
use crate::transfer;

pub(super) async fn install(config: &Config, args: InstallArgs, home: Option<&Path>) -> Result<()> {
    if let Some(path) = args.offline {
        return transfer::restore(
            config,
            transfer::RestoreInput::Bundle(&path),
            args.replace,
            home,
        )
        .await;
    }

    let (mut candidate, origin) = if let Some(repo) = args.release {
        release::prepare(&config.plugins, &repo, args.tag.as_deref(), None).await?
    } else if let Some(repo) = args.github {
        github::prepare(&config.plugins, &repo, args.rev, args.package, args.bin).await?
    } else {
        let input = args.file.context("需要插件文件或 --github")?;
        from_file_or_id(&config.plugins, &input, args.tag.as_deref()).await?
    };
    candidate.info.local_command = args.local_command;
    let info = candidate
        .publish(
            config,
            origin,
            Publish::Install {
                replace: args.replace,
            },
        )
        .await?;
    outln!("已安装 {}", info.id)?;
    discovery::print_example(config, &info, home)
}

async fn from_file_or_id(
    plugins: &Path,
    input: &Path,
    tag: Option<&str>,
) -> Result<(Candidate, Source)> {
    if let Some(id) = discovery::install_id(input)? {
        let repo = discovery::repo_for_id(id)?;
        let (candidate, origin) = release::prepare(plugins, repo, tag, None).await?;
        ensure!(
            candidate.info.id == id,
            "请求安装 {id}，但 {repo} 发布的插件 ID 为 {}",
            candidate.info.id
        );
        return Ok((candidate, origin));
    }
    ensure!(
        tag.is_none(),
        "{} 按本地路径处理，无法使用 --tag。要安装指定 Release，请使用完整插件 ID 或 --release OWNER/REPO",
        input.display()
    );
    let path = input.canonicalize().with_context(|| {
        format!(
            "无法打开本地文件 {}。用 dm search 查看可安装的插件",
            input.display()
        )
    })?;
    Ok((
        Candidate::prepare(plugins, &path).await?,
        Source::file(&path)?,
    ))
}

fn download_repo(config: &Config, selector: &str) -> Result<String> {
    if !selector.starts_with('@') && selector.contains('/') {
        return Ok(selector.to_owned());
    }
    let db = Catalog::read(&config.data)?;
    let installed = if selector.starts_with('@') {
        db.installed(selector)?
    } else {
        Some(db.select_installed(selector)?)
    };
    if let Some(plugin) = installed {
        if let Some(repo) = plugin.origin.github_repo() {
            return Ok(repo.to_owned());
        }
        return Ok(discovery::repo_for_id(&plugin.info.id)?.to_owned());
    }
    Ok(discovery::repo_for_id(selector)?.to_owned())
}

pub(super) async fn download(
    config: &Config,
    selector: &str,
    tag: Option<&str>,
    target: &str,
    output: &Path,
) -> Result<()> {
    let repo = download_repo(config, selector)?;
    let tmp = tempfile::NamedTempFile::new_in(transfer::parent(output))?;
    release::lookup(&repo, tag)
        .await?
        .download(&repo, target, tmp.path())
        .await?;
    tmp.persist_noclobber(output)?;
    outln!("已下载 {}", output.display())
}
