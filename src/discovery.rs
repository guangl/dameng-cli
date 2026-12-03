use crate::catalog::{PluginInfo, is_builtin};
use crate::diagnostics::outln;
use anyhow::{Result, bail};
use std::path::Path;

pub struct DirectoryEntry {
    pub id: &'static str,
    pub repo: &'static str,
    description: &'static str,
    keywords: &'static str,
    bin: &'static str,
    example: &'static str,
}

pub const DIRECTORY: &[DirectoryEntry] = &[
    DirectoryEntry {
        id: "@guangl/dm-database-upgrade-remind",
        repo: "guangl/dm-database-upgrade-remind",
        description: "比较达梦版本的默认参数，生成升级评审报告",
        keywords: "对比 差异 配置 compare upgrade defaults",
        bin: "dm-database-upgrade-remind",
        example: "--help",
    },
    DirectoryEntry {
        id: "@guangl/sqllog2db",
        repo: "guangl/dm-database-sqllog2db",
        description: "解析达梦 SQL 日志，导出 Parquet 或 CSV",
        keywords: "分析 归档 log export",
        bin: "sqllog2db",
        example: "--help",
    },
];

pub fn default_example(id: &str, source: &str) -> Option<&'static str> {
    let repo = source.strip_prefix("https://github.com/")?;
    let repo = repo.split_once('@').map_or(repo, |(repo, _)| repo);
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    DIRECTORY
        .iter()
        .find(|plugin| plugin.id == id && plugin.repo.eq_ignore_ascii_case(repo))
        .map(|plugin| plugin.example)
}

impl DirectoryEntry {
    pub fn short_name(&self) -> &str {
        self.id.split_once('/').unwrap().1
    }
}

pub fn source_install_help() -> String {
    let mut help = String::from("从源码安装（需要 Git 和 Cargo）：");
    for plugin in DIRECTORY {
        help.push_str(&format!(
            "\n  dm install --github {} --bin {}",
            plugin.repo, plugin.bin
        ));
    }
    help
}

fn match_short_name(directory: &[DirectoryEntry], name: &str) -> Result<Option<&'static str>> {
    let ids: Vec<_> = directory
        .iter()
        .filter(|p| p.short_name() == name)
        .map(|p| p.id)
        .collect();
    match ids.as_slice() {
        [] => Ok(None),
        [id] => Ok(Some(*id)),
        _ => bail!("插件短名 {name} 重名，请使用完整 ID：{}", ids.join("、")),
    }
}

pub fn install_id(path: &Path) -> Result<Option<&str>> {
    let Some(value) = path.to_str() else {
        return Ok(None);
    };
    if value.starts_with('@') && value.contains('/') {
        return Ok(Some(value));
    }
    if path.file_name() != Some(path.as_os_str()) {
        return Ok(None);
    }
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match_short_name(DIRECTORY, value),
        Ok(_) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn print_first_install(prefix: &str) -> Result<()> {
    outln!("还没有安装插件。按用途选择一个：")?;
    for plugin in DIRECTORY {
        outln!("{}\t{prefix} install {}", plugin.description, plugin.id)?;
    }
    Ok(())
}

pub fn print_getting_started() {
    crate::diagnostics::stderr(format_args!(
        "还没有安装插件。运行 dm search 查看插件目录。"
    ));
}

pub fn search(keywords: &[String], installed: &[(PluginInfo, String)], prefix: &str) -> Result<()> {
    let query = keywords.join(" ").to_lowercase();
    let mut matches = DIRECTORY
        .iter()
        .filter(|plugin| {
            let searchable = format!(
                "{} {} {} {}",
                plugin.id, plugin.repo, plugin.description, plugin.keywords
            )
            .to_lowercase();
            query
                .split_whitespace()
                .all(|term| searchable.contains(term))
        })
        .peekable();
    if matches.peek().is_none() {
        crate::diagnostics::stderr(format_args!(
            "插件目录中没有匹配的插件。运行 {prefix} search 查看全部条目。"
        ));
        return Ok(());
    }

    outln!("用途\t下一步")?;
    for plugin in matches {
        let description = plugin.description;
        let Some((info, _)) = installed.iter().find(|(p, _)| p.id == plugin.id) else {
            outln!("{description}\t{prefix} install {}", plugin.id)?;
            continue;
        };
        let name = info.command_name();
        if is_builtin(name)
            || installed
                .iter()
                .any(|(p, _)| p.id != info.id && p.command_name() == name)
        {
            outln!(
                "{description}（执行名 {name} 重名）\t{prefix} show {}",
                info.id
            )?;
        } else {
            outln!("{description}\t{prefix} {name} --help")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::default_example;

    #[test]
    fn ambiguous_short_name_lists_full_ids() {
        let directory = [
            super::DirectoryEntry {
                id: "@first/tool",
                ..super::DIRECTORY[0]
            },
            super::DirectoryEntry {
                id: "@second/tool",
                ..super::DIRECTORY[0]
            },
        ];
        let error = super::match_short_name(&directory, "tool")
            .unwrap_err()
            .to_string();
        assert!(error.contains("@first/tool") && error.contains("@second/tool"));
    }

    #[test]
    fn known_examples_match_both_id_and_repository_including_pinned_sources() {
        let source = "https://github.com/Guangl/dm-database-upgrade-remind.git@stable";
        assert_eq!(
            default_example("@guangl/dm-database-upgrade-remind", source),
            Some("--help")
        );
        assert_eq!(
            default_example("@other/dm-database-upgrade-remind", source),
            None
        );
        assert_eq!(
            default_example(
                "@guangl/dm-database-upgrade-remind",
                "https://github.com/other/dm-database-upgrade-remind"
            ),
            None
        );
    }
}
