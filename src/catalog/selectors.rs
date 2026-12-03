use std::path::Path;
use std::sync::LazyLock;

use anyhow::{Context, Result, ensure};
use clap::{Command, CommandFactory};
use duckdb::params;

use super::model::validate_command;
use super::{Catalog, Installed, PluginInfo, validate_id};

pub fn is_builtin(name: &str) -> bool {
    static CLI: LazyLock<Command> = LazyLock::new(|| {
        let mut cli = crate::cli::Cli::command();
        cli.build();
        cli
    });
    CLI.find_subcommand(name).is_some()
}

pub fn validate_local_command(name: &str) -> Result<()> {
    validate_command(name)?;
    ensure!(!is_builtin(name), "{name} 是 dm 内置命令");
    Ok(())
}

fn command_owners<'a>(plugins: &'a [(PluginInfo, String)], name: &str) -> Vec<&'a str> {
    plugins
        .iter()
        .filter(|(info, _)| info.command_name() == name)
        .map(|(info, _)| info.id.as_str())
        .collect()
}

impl Catalog {
    pub fn check_local_command(&self, id: &str, name: &str) -> Result<()> {
        validate_local_command(name)?;
        if let Some((other, _)) = self
            .list()?
            .into_iter()
            .find(|(info, _)| info.id != id && info.command_name() == name)
        {
            anyhow::bail!("命令名 {name} 已被 {} 使用", other.id);
        }
        Ok(())
    }

    pub fn check_restore_command(&self, incoming: &PluginInfo) -> Result<()> {
        if let Some(alias) = &incoming.local_command {
            return self.check_local_command(&incoming.id, alias);
        }
        let name = incoming.command_name();
        if let Some((owner, _)) = self
            .list()?
            .into_iter()
            .find(|(info, _)| info.id != incoming.id && info.local_command.as_deref() == Some(name))
        {
            anyhow::bail!(
                "命令名 {name} 已被 {} 用作本地命令，无法恢复 {}",
                owner.id,
                incoming.id
            );
        }
        Ok(())
    }

    pub fn rename_command(
        &self,
        data: &Path,
        selector: &str,
        name: Option<&str>,
    ) -> Result<String> {
        let mut plugin = self.select_installed(selector)?;
        let id = &plugin.info.id;
        let _lock = crate::hooks::lock(data, id)?;
        if let Some(name) = name {
            self.check_local_command(id, name)?;
        }
        self.conn.execute(
            "UPDATE plugins SET local_command=? WHERE id=?",
            params![name, id],
        )?;
        plugin.info.local_command = name.map(str::to_owned);
        Ok(plugin.info.command_name().to_owned())
    }

    pub fn rename_if_current(&self, old: &Installed, alias: &str) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE plugins SET local_command=? WHERE id=? AND executable=?
             AND local_command IS NOT DISTINCT FROM ?",
            params![alias, old.info.id, old.executable, old.info.local_command],
        )?;
        ensure!(changed == 1, "{} 已被其他进程修改，请重试", old.info.id);
        Ok(())
    }

    pub fn resolve_command(&self, selector: &str) -> Result<Option<Installed>> {
        let scoped = selector.starts_with('@');
        if scoped {
            validate_id(selector)?;
        } else {
            validate_command(selector)?;
        }

        let plugins = self.list()?;
        let command = if scoped {
            let Some((info, _)) = plugins.iter().find(|(info, _)| info.id == selector) else {
                return Ok(None);
            };
            info.command_name()
        } else {
            selector
        };
        let ids = command_owners(&plugins, command);
        match ids.as_slice() {
            [] => Ok(None),
            [id] if !is_builtin(command) => self.installed(id),
            [id] => anyhow::bail!(
                "插件 {id} 的执行名 {command} 与 dm 内置命令重名，请先运行 dm rename {id} <新命令名>"
            ),
            [first, ..] => anyhow::bail!(
                "多个插件使用执行名 {command}：{}。请先用 dm rename {first} <新命令名> 改名，直到执行名唯一。",
                ids.join("、")
            ),
        }
    }

    /// Management selectors address an explicit ID even if its execution name collides.
    pub fn select_installed(&self, selector: &str) -> Result<Installed> {
        let plugin = if selector.starts_with('@') {
            self.installed(selector)?
        } else {
            let plugins = self.list()?;
            let matches = command_owners(&plugins, selector);
            match matches.as_slice() {
                [] => None,
                [id] => self.installed(id)?,
                _ => anyhow::bail!(
                    "命令名 {selector} 对应多个插件，请指定完整 ID：{}",
                    matches.join("、")
                ),
            }
        };
        plugin.with_context(|| format!("找不到已安装的插件 {selector}"))
    }
}
