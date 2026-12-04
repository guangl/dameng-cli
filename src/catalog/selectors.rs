use std::path::Path;
use std::sync::LazyLock;

use anyhow::{Context, Result, ensure};
use clap::{Command, CommandFactory};
use duckdb::params;

use super::model::validate_command;
use super::records::{INFO, SOURCE_COLUMNS, installed_row};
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

// Keep the precedence in sync with PluginInfo::command_name.
const COMMAND_NAME: &str =
    "coalesce(local_command, declared_command, substr(id, strpos(id, '/') + 1))";

impl Catalog {
    pub fn check_local_command(&self, id: &str, name: &str) -> Result<()> {
        validate_local_command(name)?;
        let other: Option<String> = self.conn.query_row(
            &format!("SELECT min(id) FROM plugins WHERE id <> ? AND {COMMAND_NAME} = ?"),
            [id, name],
            |r| r.get(0),
        )?;
        if let Some(other) = other {
            anyhow::bail!("命令名 {name} 已被 {other} 使用");
        }
        Ok(())
    }

    pub fn check_restore_command(&self, incoming: &PluginInfo) -> Result<()> {
        if let Some(alias) = &incoming.local_command {
            return self.check_local_command(&incoming.id, alias);
        }
        let name = incoming.command_name();
        let owner: Option<String> = self.conn.query_row(
            "SELECT min(id) FROM plugins WHERE id <> ? AND local_command = ?",
            [&incoming.id, name],
            |r| r.get(0),
        )?;
        if let Some(owner) = owner {
            anyhow::bail!(
                "命令名 {name} 已被 {owner} 用作本地命令，无法恢复 {}",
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
        let _lock = crate::plugins::hooks::lock(data, id)?;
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
        if selector.starts_with('@') {
            validate_id(selector)?;
        } else {
            validate_command(selector)?;
        }
        self.lookup_command(selector, true)
    }

    /// Management selectors address an explicit ID even if its execution name collides.
    pub fn select_installed(&self, selector: &str) -> Result<Installed> {
        let plugin = if selector.starts_with('@') {
            self.installed(selector)?
        } else {
            self.lookup_command(selector, false)?
        };
        plugin.with_context(|| format!("找不到已安装的插件 {selector}"))
    }

    fn lookup_command(&self, selector: &str, for_execution: bool) -> Result<Option<Installed>> {
        // A scoped invocation must check all owners of that plugin's effective name, too.
        let target = if selector.starts_with('@') {
            format!("(SELECT {COMMAND_NAME} FROM plugins WHERE id = ?)")
        } else {
            "?".into()
        };
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {INFO}, {SOURCE_COLUMNS} FROM plugins WHERE {COMMAND_NAME} = {target}"
        ))?;
        let mut rows = stmt.query([selector])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let plugin = installed_row(row)?;
        let command = plugin.info.command_name();
        if let Some(other) = rows.next()? {
            let mut ids = vec![plugin.info.id.clone(), other.get(0)?];
            while let Some(row) = rows.next()? {
                ids.push(row.get(0)?);
            }
            ids.sort_unstable();
            let owners = ids.join("、");
            if for_execution {
                anyhow::bail!(
                    "多个插件使用执行名 {command}：{owners}。请先用 dm rename {} <新命令名> 改名，直到执行名唯一。",
                    ids[0]
                );
            }
            anyhow::bail!("命令名 {selector} 对应多个插件，请指定完整 ID：{owners}");
        }
        if for_execution && is_builtin(command) {
            let id = &plugin.info.id;
            anyhow::bail!(
                "插件 {id} 的执行名 {command} 与 dm 内置命令重名，请先运行 dm rename {id} <新命令名>"
            );
        }
        plugin.validate()?;
        Ok(Some(plugin))
    }
}
