use crate::catalog::PluginInfo;

pub struct Builtin {
    pub id: &'static str,
    name: &'static str,
    description: &'static str,
}

pub const PLUGINS: &[Builtin] = &[
    Builtin {
        id: "instance",
        name: "实例概况",
        description: "实例版本、启动时间和运行状态",
    },
    Builtin {
        id: "sessions",
        name: "会话分布",
        description: "按状态统计当前连接数",
    },
    Builtin {
        id: "tablespaces",
        name: "表空间清单",
        description: "表空间状态和文件数",
    },
    Builtin {
        id: "user-tables",
        name: "用户表清单",
        description: "列出当前用户的表",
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
}
