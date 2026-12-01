# 达梦数据库 Rust 插件管理器

`dameng_cli` 管理内置 Rust 插件与独立编译的 Rust 插件程序。运行 `cargo install --path . --locked` 安装管理器，也可以用 `cargo run -- list` 直接查看插件列表。

## 安装插件

**从 GitHub 源码安装**需要 GitHub 仓库包含可由 Cargo 安装的 Rust 二进制 crate，以及本机 Rust 工具链。把下面的 `OWNER/REPO` 换成插件仓库，也支持完整的 GitHub HTTPS 地址。

```sh
dameng_cli install --github OWNER/REPO
dameng_cli install --github OWNER/REPO --rev COMMIT --package PACKAGE --bin BINARY
```

管理器调用 `cargo install --git` 编译，读取生成程序的插件信息，再将程序保存到插件目录。`--rev` 可固定提交。有多个包或程序目标时，用 `--package` 和 `--bin` 选择。

**从可执行文件安装**只需提供本平台的插件程序。管理器复制程序，安装后可以移动原始文件。以下示例从仓库根目录运行，可验证完整流程。

```sh
cargo build --release --manifest-path examples/log-levels/Cargo.toml
dameng_cli install examples/log-levels/target/release/log-levels
dameng_cli list
dameng_cli show log-levels
dameng_cli run log-levels -- /path/to/dm.log
dameng_cli disable log-levels
dameng_cli enable log-levels
dameng_cli remove log-levels
```

两种安装方式都可加 `--replace` 替换同一 ID 的已有程序，保留启停状态。编译或元数据校验失败时原版本仍可使用。安装期间会执行仓库的 Cargo 构建代码和插件的元数据命令，请选择信任的来源。

## 编写 Rust 插件

[日志统计示例](examples/log-levels/src/main.rs) 是一个可独立编译的 Rust 程序，演示了不连接数据库的运维功能。自定义插件实现以下两个入口。

| 调用 | 插件行为 |
| --- | --- |
| `程序 --dameng-plugin-info` | 将下面格式的 UTF-8 TOML 写入标准输出并成功退出。此入口应能离线运行。 |
| `程序 [参数...]` | 在 Rust 的 `main` 中执行功能。管理器逐项转发 `run ID --` 后的参数，并继承当前目录、环境和标准输入输出。 |

```toml
api_version = 1
id = "log-levels"
name = "日志级别统计"
description = "按行统计含 ERROR 或 WARN 级别标记的日志"
version = "0.1.0"
```

ID 以小写字母或数字开头，可包含连字符和下划线。同一插件发布新版本时保留 ID。需要访问 DM8 的插件可以自行引入 Rust 数据库驱动。

## 内置数据库插件

| ID | 功能 |
| --- | --- |
| `instance` | 实例版本、启动时间和运行状态 |
| `sessions` | 按会话状态统计连接数 |
| `tablespaces` | 表空间名称、状态和文件数 |
| `user-tables` | 当前用户的表名 |

内置插件通过 dm-pure 驱动连接 DM8。设置 `DM_USER`、`DM_PASSWORD` 后运行 `dameng_cli run sessions`，可通过 `DM_HOST` 和 `DM_PORT` 覆盖默认目标 `127.0.0.1:5236`。查询账号需要相应视图的读取权限。`dameng_cli sql sessions` 可离线查看查询语句。[dm-pure 驱动](https://docs.rs/dm-pure/) · [达梦动态视图](https://eco.dameng.com/document/dm/zh-cn/pm/dynamic-management.html)

管理目录默认为 `~/.config/dameng_cli`，支持 `XDG_CONFIG_HOME`。可以用 `DAMENG_CLI_HOME` 或优先级更高的 `--home <目录>` 覆盖。首次使用新版目录时沿用旧版内置插件的停用状态。旧自定义 SQL 定义保存在原 `catalog.toml`，如需继续使用，请将逻辑移入 Rust 程序再安装。
