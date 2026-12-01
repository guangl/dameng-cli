# 达梦数据库插件管理器

`dameng_cli` 在本地管理一组可复用的达梦 SQL 脚本。直接运行即可查看插件 ID、来源、启用状态和用途。

```sh
cargo run -- list
cargo run -- sql instance
```

| 内置插件 | 用途 |
| --- | --- |
| `instance` | 查看实例版本、启动时间和运行状态 |
| `sessions` | 按会话状态统计连接数 |
| `tablespaces` | 列出表空间、状态和数据文件数 |
| `user-tables` | 查看当前用户的表 |

## 安装自定义插件

将下面的内容保存为 `my-tables.toml`。也可以用 `cargo run -- show sessions > my-sessions.toml` 导出内置定义，更换 ID 并编辑查询。

```toml
id = "my-tables"
name = "业务表统计"
description = "统计当前用户下以 APP_ 开头的表"
sql = """
SELECT COUNT(*) AS TABLE_COUNT
FROM USER_TABLES
WHERE SUBSTR(TABLE_NAME, 1, 4) = 'APP_';
"""
```

```sh
cargo run -- install my-tables.toml
cargo run -- sql my-tables
cargo run -- disable my-tables
cargo run -- install --replace my-tables.toml
cargo run -- enable my-tables
cargo run -- run my-tables --login REPORT@dmsvc
cargo run -- remove my-tables
```

首次安装即启用。修改 TOML 后用 `install --replace` 更新同一 ID，原启停状态会保留。停用后仍可用 `show` 查看定义。`remove` 适用于自定义插件，内置插件可用 `disable` 停用。

`sql` 将脚本输出到标准输出。`run` 调用 PATH 中的达梦客户端 `disql`，使用指定账号权限执行脚本，由客户端提示输入密码。插件正文采用 DIsql 脚本语法，SQL 语句需带结束符。脚本在临时目录中执行，引用其他文件时请使用绝对路径。安装前可直接查看 TOML 中的完整脚本。

管理数据默认保存在 `~/.config/dameng_cli`。设置了 `XDG_CONFIG_HOME` 时使用其下的 `dameng_cli` 目录，可用 `DAMENG_CLI_HOME` 或优先级更高的 `--home <目录>` 覆盖。

动态视图字段和客户端脚本用法可查阅达梦手册。[动态管理和性能视图](https://eco.dameng.com/document/dm/zh-cn/pm/dynamic-management.html) · [DIsql 入门](https://eco.dameng.com/document/dm/zh-cn/pm/getting-started-disql.html)
