use crate::catalog::{Catalog, PluginInfo, is_builtin};
use crate::runtime::config::Config;
use crate::runtime::diagnostics::outln;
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

fn directory_entry(id: &str) -> Option<&'static DirectoryEntry> {
    DIRECTORY.iter().find(|entry| entry.id == id)
}

pub fn repo_for_id(id: &str) -> Result<&str> {
    crate::catalog::validate_id(id)?;
    Ok(directory_entry(id).map_or(&id[1..], |entry| entry.repo))
}

pub fn default_example(id: &str, source: &str) -> Option<&'static str> {
    let repo = source.strip_prefix("https://github.com/")?;
    let repo = repo.split_once('@').map_or(repo, |(repo, _)| repo);
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    directory_entry(id)
        .filter(|plugin| plugin.repo.eq_ignore_ascii_case(repo))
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

pub fn command_prefix(home: Option<&Path>) -> String {
    match home {
        Some(path) => format!("dm --home {}", shell_path(path)),
        None => "dm".to_owned(),
    }
}

pub fn print_installed(
    config: &Config,
    ids: &[String],
    home: Option<&Path>,
    action: &str,
) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    // Use a single post-hook snapshot. Release the catalog before writing to a pipe.
    let examples = match Catalog::read(&config.data) {
        Ok(db) => ids
            .iter()
            .map(|id| db.resolve_command(id))
            .collect::<Vec<_>>(),
        Err(err) => {
            crate::runtime::diagnostics::warn(err.context("暂无法读取已安装插件的示例命令"));
            for id in ids {
                outln!("{action} {id}")?;
            }
            return Ok(());
        }
    };
    let prefix = command_prefix(home);
    for (id, result) in ids.iter().zip(examples) {
        outln!("{action} {id}")?;
        match result {
            Ok(Some(installed)) => {
                let example = installed
                    .info
                    .capabilities
                    .example
                    .as_deref()
                    .or_else(|| default_example(id, &installed.origin.source));
                let name = installed.info.command_name();
                if let Some(example) = example {
                    outln!("用法示例：{prefix} {name} {example}")?;
                } else {
                    outln!("查看插件详情：{prefix} show {name}")?;
                }
            }
            Ok(None) => (),
            Err(err) => {
                crate::runtime::diagnostics::warn(
                    err.context(format!("暂无法显示 {id} 的示例命令")),
                );
                outln!("查看插件详情：{prefix} show {id}")?;
            }
        }
    }
    Ok(())
}

// Quote a displayed path for the supported Unix shells or for PowerShell on Windows.
fn shell_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    #[cfg(unix)]
    let quoted = path.replace('\'', "'\\''");
    #[cfg(not(unix))]
    let quoted = {
        let mut escaped = String::with_capacity(path.len());
        for ch in path.chars() {
            // PowerShell also treats the four typographic single quotes as delimiters.
            if matches!(ch, '\'' | '‘'..='‛') {
                escaped.push(ch);
            }
            escaped.push(ch);
        }
        escaped
    };
    format!("'{quoted}'")
}

pub fn print_first_install(prefix: &str) -> Result<()> {
    outln!("还没有安装插件。按用途选择一个：")?;
    for plugin in DIRECTORY {
        outln!("{}\t{prefix} install {}", plugin.description, plugin.id)?;
    }
    Ok(())
}

pub fn print_getting_started() {
    crate::runtime::diagnostics::stderr(format_args!(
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
        crate::runtime::diagnostics::stderr(format_args!(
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

    #[cfg(windows)]
    #[test]
    fn displayed_home_doubles_powershell_quote_characters() {
        let home = std::path::Path::new(r"C:\用户\O’Connor's CLI");
        assert_eq!(
            super::command_prefix(Some(home)),
            r"dm --home 'C:\用户\O’’Connor''s CLI'"
        );
    }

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
