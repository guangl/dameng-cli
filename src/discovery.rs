pub struct Featured {
    pub id: &'static str,
    pub repo: &'static str,
    description: &'static str,
    keywords: &'static str,
    bin: &'static str,
}

pub const FEATURED: &[Featured] = &[
    Featured {
        id: "@guangl/upgrade-remind",
        repo: "guangl/dm-upgrade-remind",
        description: "比较达梦版本的默认参数，生成升级评审报告",
        keywords: "对比 差异 配置 compare upgrade defaults",
        bin: "upgrade-remind",
    },
    Featured {
        id: "@guangl/sqllog2db",
        repo: "guangl/dm-database-sqllog2db",
        description: "解析达梦 SQL 日志，导出 Parquet 或 CSV",
        keywords: "分析 归档 log export",
        bin: "sqllog2db",
    },
];

impl Featured {
    fn install_command(&self) -> String {
        format!("dm install --github {} --bin {}", self.repo, self.bin)
    }
}

pub fn print_getting_started() {
    eprintln!("还没有安装插件。可用 dm search 日志 按用途查找，或用 Git 和 Cargo 从源码安装：");
    for plugin in FEATURED {
        eprintln!("  {}\n    {}", plugin.description, plugin.install_command());
    }
}

pub fn search(keywords: &[String]) {
    let query = keywords.join(" ").to_lowercase();
    let mut found = false;
    for plugin in FEATURED {
        let searchable = format!(
            "{} {} {} {}",
            plugin.id, plugin.repo, plugin.description, plugin.keywords
        )
        .to_lowercase();
        if query
            .split_whitespace()
            .all(|term| searchable.contains(term))
        {
            if !found {
                println!("插件 ID\t用途\t安装命令（需要 Git 和 Cargo）");
                found = true;
            }
            println!(
                "{}\t{}\t{}",
                plugin.id,
                plugin.description,
                plugin.install_command()
            );
        }
    }
    if !found {
        eprintln!("精选目录中没有匹配的插件。运行 dm search 查看全部条目。");
    }
}
