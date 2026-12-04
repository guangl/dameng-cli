use std::collections::BTreeMap;
use std::io::{self, IsTerminal};
use std::path::Path;

use anyhow::Result;

use crate::catalog::{self, Catalog};
use crate::cli::{ConfigPath, InfoFormat};
use crate::plugins::{discovery, install};
use crate::runtime::config::Config;
use crate::runtime::diagnostics::{outln, output};

pub fn overview(config: &Config, home: Option<&Path>) -> Result<()> {
    let items = Catalog::read(&config.data)?.list()?;
    let prefix = discovery::command_prefix(home);
    if items.is_empty() {
        discovery::print_first_install(&prefix)?;
        return Ok(());
    }
    let mut names = BTreeMap::new();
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

pub(super) fn list(config: &Config) -> Result<()> {
    let items = Catalog::read(&config.data)?.list()?;
    outln!("ID\t来源\t版本\t名称\t说明\t命令")?;
    if items.is_empty() && io::stdout().is_terminal() && io::stderr().is_terminal() {
        discovery::print_getting_started();
    }
    for (plugin, origin) in items {
        outln!(
            "{}\t{origin}\t{}\t{}\t{}\t{}",
            plugin.id,
            plugin.version,
            plugin.name,
            plugin.description,
            plugin.command_name()
        )?;
    }
    Ok(())
}

pub(super) fn show(
    config: &Config,
    selector: &str,
    path_only: bool,
    format: InfoFormat,
) -> Result<()> {
    let db = Catalog::read(&config.data)?;
    let plugin = db.select_installed(selector)?;
    if path_only {
        let id = &plugin.info.id;
        let path = config.plugins.join(plugin.executable);
        install::require_program(
            &path,
            format_args!("找不到 {id} 的可执行文件 {}", path.display()),
        )?;
        drop(db);
        return outln!("{}", path.display());
    }
    drop(db);
    let mut info = toml::Table::try_from(&plugin.info)?;
    if let Some(name) = plugin.info.local_command {
        info.insert("local_command".into(), name.into());
    }
    info.insert("source".into(), plugin.origin.source.into());
    if let Some(tag) = plugin.origin.release_tag {
        info.insert("release_tag".into(), tag.into());
    }
    match format {
        InfoFormat::Toml => output(format_args!("{}", toml::to_string_pretty(&info)?)),
        InfoFormat::Json => outln!("{}", serde_json::to_string_pretty(&info)?),
    }
}

pub(super) fn config(config: &Config, path: Option<ConfigPath>) -> Result<()> {
    if let Some(path) = path {
        let path = match path {
            ConfigPath::Config => &config.path,
            ConfigPath::Plugins => &config.plugins,
            ConfigPath::Data => &config.data,
            ConfigPath::Log => &config.log_path,
        };
        return outln!("{}", path.display());
    }
    outln!(
        "配置文件  {}\n插件目录  {}\n数据目录  {}\n插件数据库  {}\n日志文件  {}\n日志级别  {:?}",
        config.path.display(),
        config.plugins.display(),
        config.data.display(),
        config.data.join(catalog::DATABASE).display(),
        config.log_path.display(),
        config.level
    )
}
