use std::env;
use std::io::{self, Write};

use anyhow::{Context, Result, bail};
use dm_pure::{DmClient, ExecuteResult, Value};

use crate::catalog::PluginInfo;

pub struct Builtin {
    pub id: &'static str,
    name: &'static str,
    description: &'static str,
    pub query: &'static str,
}

pub const PLUGINS: &[Builtin] = &[
    Builtin {
        id: "instance",
        name: "实例概况",
        description: "实例版本、启动时间和运行状态",
        query: "SELECT INSTANCE_NAME, HOST_NAME, DB_VERSION, START_TIME, STATUS$, MODE$ FROM V$INSTANCE",
    },
    Builtin {
        id: "sessions",
        name: "会话分布",
        description: "按状态统计当前连接数",
        query: "SELECT STATE, COUNT(*) AS SESSION_COUNT FROM V$SESSIONS GROUP BY STATE ORDER BY SESSION_COUNT DESC",
    },
    Builtin {
        id: "tablespaces",
        name: "表空间清单",
        description: "表空间状态和文件数",
        query: "SELECT NAME, STATUS$, FILE_NUM FROM V$TABLESPACE ORDER BY NAME",
    },
    Builtin {
        id: "user-tables",
        name: "用户表清单",
        description: "列出当前用户的表",
        query: "SELECT TABLE_NAME FROM USER_TABLES ORDER BY TABLE_NAME",
    },
];

pub fn find(id: &str) -> Option<&'static Builtin> {
    PLUGINS.iter().find(|item| item.id == id)
}

impl Builtin {
    pub fn info(&self) -> PluginInfo {
        PluginInfo {
            api_version: 1,
            id: self.id.into(),
            name: self.name.into(),
            description: self.description.into(),
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }

    pub fn run(&self) -> Result<()> {
        let host = env::var("DM_HOST").unwrap_or_else(|_| "127.0.0.1".into());
        let port = env::var("DM_PORT")
            .unwrap_or_else(|_| "5236".into())
            .parse()
            .context("无效的 DM_PORT")?;
        let user = env::var("DM_USER").context("请设置 DM_USER")?;
        let pwd = env::var("DM_PASSWORD").context("请设置 DM_PASSWORD")?;
        let mut db = DmClient::new(&host, port, &user, &pwd);
        db.connect().context("连接达梦失败")?;
        let result = db.execute(self.query, &[]);
        db.close();
        let ExecuteResult::Query { columns, rows } = result? else {
            bail!("达梦未返回结果集")
        };
        let mut out = io::BufWriter::new(io::stdout().lock());
        writeln!(
            out,
            "{}",
            columns
                .iter()
                .map(|col| col.name.as_str())
                .collect::<Vec<_>>()
                .join("\t")
        )?;
        for row in rows {
            writeln!(
                out,
                "{}",
                row.iter().map(display).collect::<Vec<_>>().join("\t")
            )?;
        }
        out.flush()?;
        Ok(())
    }
}

fn display(value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Str(s) | Value::Interval(s) | Value::Decimal(s) => s.clone(),
        Value::Int(n) => n.to_string(),
        Value::BigInt(n) => n.to_string(),
        Value::TinyInt(n) => n.to_string(),
        Value::SmallInt(n) => n.to_string(),
        Value::Bool(n) => n.to_string(),
        Value::Real(n) => n.to_string(),
        Value::Double(n) => n.to_string(),
        Value::Date(d) => d.to_string(),
        Value::Time(d) => d.to_string(),
        Value::DateTime(d) => d.to_string(),
        Value::Bytes(b) | Value::Raw(b) => b.iter().map(|n| format!("{n:02x}")).collect(),
    }
}
