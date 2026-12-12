//! Check a proposed set of activations against one catalog snapshot.
//! A batch can exchange names, so compare the final owners, never intermediate rows.
use std::collections::BTreeMap;

use anyhow::{Result, ensure};

use super::selectors::COMMAND_NAME;
use super::{Catalog, Installed, PluginInfo, validate_local_command};

pub struct Change<'a> {
    id: &'a str,
    expected: Option<&'a Installed>,
    name: &'a str,
    explicit: bool,
}

impl<'a> Change<'a> {
    pub fn install(info: &'a PluginInfo, expected: Option<&'a Installed>) -> Self {
        Self {
            id: &info.id,
            expected,
            name: info.command_name(),
            explicit: info.local_command.is_some(),
        }
    }

    pub fn retain(old: &'a Installed, rename: Option<&'a str>) -> Self {
        let mut change = Self::install(&old.info, Some(old));
        if let Some(name) = rename {
            change.name = name;
            change.explicit = true;
        }
        change
    }
}

fn check_owners(
    name: &str,
    (id, explicit): (&str, bool),
    (other, alias): (&str, bool),
) -> Result<()> {
    // Two declared defaults may coexist. An explicitly assigned name must stay unique.
    ensure!(
        !explicit && !alias,
        "命令名 {name} 同时分配给 {id} 和 {other}，请先用 dm rename 调整命名"
    );
    Ok(())
}

impl Catalog {
    pub fn check_changes<'a>(&self, changes: impl IntoIterator<Item = Change<'a>>) -> Result<()> {
        let mut expected = BTreeMap::new();
        let mut commands = BTreeMap::new();
        for change in changes {
            let id = change.id;
            let name = change.name;
            if change.explicit {
                validate_local_command(name)?;
            }
            let owner = (id, change.explicit);
            ensure!(expected.insert(id, change).is_none(), "插件 {id} 重复");
            if let Some(other) = commands.insert(name, owner) {
                check_owners(name, owner, other)?;
            }
        }

        // Avoid deserializing plugin metadata for unrelated owners. For a single
        // command, only the expected row and owners of its name are relevant.
        let filter = expected
            .values()
            .next()
            .filter(|_| expected.len() == 1)
            .map(|change| [change.id, change.name]);
        let mut sql = format!("SELECT id, executable, local_command, {COMMAND_NAME} FROM plugins");
        if filter.is_some() {
            sql.push_str(&format!(" WHERE id=? OR {COMMAND_NAME}=?"));
        }
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = match filter {
            Some(params) => stmt.query(params)?,
            None => stmt.query([])?,
        };
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let alias: Option<String> = row.get(2)?;
            if let Some(change) = expected.remove(id.as_str()) {
                let executable: String = row.get(1)?;
                ensure!(
                    change.expected.is_some_and(
                        |p| p.executable == executable && p.info.local_command == alias
                    ),
                    "{id} 已被其他进程修改，请重新检查"
                );
            } else {
                let name: String = row.get(3)?;
                if let Some(owner) = commands.get(name.as_str()) {
                    check_owners(&name, *owner, (&id, alias.is_some()))?;
                }
            }
        }
        for (id, change) in expected {
            ensure!(
                change.expected.is_none(),
                "{id} 已被其他进程修改，请重新检查"
            );
        }
        Ok(())
    }
}
