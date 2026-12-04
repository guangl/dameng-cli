mod index;
mod upgrade;

use std::collections::BTreeMap;

use anyhow::{Result, ensure};

use crate::catalog::Catalog;
use crate::runtime::blocking;
use crate::runtime::config::Config;
use crate::runtime::diagnostics::outln;
use upgrade::{Outcome, process_plugin};

#[derive(Clone, Copy)]
pub enum Operation {
    Update,
    Upgrade { dry_run: bool },
}

pub async fn process(config: &Config, ids: Vec<String>, operation: Operation) -> Result<()> {
    let data = config.data.clone();
    let summarize = ids.is_empty() && matches!(operation, Operation::Upgrade { dry_run: true });
    let selected = blocking(move || {
        let db = Catalog::read(&data)?;
        if ids.is_empty() {
            db.all_installed()
        } else {
            let mut selected = BTreeMap::new();
            for selector in ids {
                let plugin = db.select_installed(&selector)?;
                selected.insert(plugin.info.id.clone(), plugin);
            }
            Ok(selected.into_values().collect())
        }
    })
    .await?;
    let mut refreshed =
        index::refresh(config, &selected, matches!(operation, Operation::Update)).await?;
    let mut failed = 0;
    let (mut current, mut pinned, mut ahead) = (0, 0, 0);
    for plugin in &selected {
        let name = &plugin.info.id;
        match process_plugin(config, plugin, operation, refreshed.remove(name.as_str())).await {
            Ok(result) => {
                let (message, count) = match result {
                    Outcome::Detail(message) => (message, None),
                    Outcome::Current(message) => (message, Some(&mut current)),
                    Outcome::Pinned(message) => (message, Some(&mut pinned)),
                    Outcome::Ahead(message) => (message, Some(&mut ahead)),
                };
                if let Some(count) = count.filter(|_| summarize) {
                    *count += 1;
                } else {
                    outln!("{name}  {message}")?;
                }
                log::info!("{name} {message}");
            }
            Err(e) => {
                failed += 1;
                let message = crate::runtime::diagnostics::describe(&e);
                log::error!("{name} {message}");
                crate::runtime::diagnostics::stderr(format_args!("{name}  {message}"));
            }
        }
    }
    let summary: Vec<_> = [
        (current, "已是最新"),
        (pinned, "固定提交"),
        (ahead, "高于来源版本"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, status)| format!("{count} 个{status}"))
    .collect();
    if !summary.is_empty() {
        outln!("{}", summary.join("，"))?;
    }
    ensure!(failed == 0, "{failed} 个插件处理失败");
    match operation {
        Operation::Update => outln!("已刷新插件索引")?,
        Operation::Upgrade { .. } if selected.is_empty() => outln!("没有需要升级的插件")?,
        _ => {}
    }
    Ok(())
}
