# 达梦数据库 Rust 插件管理器

`dm-cli` 提供内置插件目录，并管理独立编译的 Rust 插件程序。运行 `cargo install --path . --locked` 安装管理器，安装后，在任意目录运行 `dm-cli` 即可查看插件列表。

## 安装插件

**从 GitHub 源码安装**需要 GitHub 仓库包含可由 Cargo 安装的 Rust 二进制 crate，以及本机 Rust 工具链。把下面的 `OWNER/REPO` 换成插件仓库，也支持完整的 GitHub HTTPS 地址。

```sh
dm-cli install --github OWNER/REPO
dm-cli install --github OWNER/REPO --rev COMMIT --package PACKAGE --bin BINARY
```

管理器调用 `cargo install --git` 编译，读取生成程序的插件信息，再将程序保存到插件目录。`--rev` 可固定提交。有多个包或程序目标时，用 `--package` 和 `--bin` 选择。

**从可执行文件安装**只需提供本平台的插件程序。管理器复制程序，安装后可以移动原始文件。以下示例从仓库根目录运行，可验证完整流程。

```sh
cargo build --release --manifest-path examples/log-levels/Cargo.toml
dm-cli install examples/log-levels/target/release/log-levels
dm-cli list
dm-cli show log-levels
dm-cli update
dm-cli upgrade log-levels
dm-cli remove log-levels
```

两种安装方式都可加 `--replace` 替换同一 ID 的已有程序。编译或元数据校验失败时原版本仍可使用。安装期间会执行仓库的 Cargo 构建代码和插件的元数据命令，请选择信任的来源。

## 检查和升级

命令用法参照 [Homebrew 手册](https://docs.brew.sh/Manpage)。

```sh
dm-cli update                  # 刷新所有已登记插件来源的索引
dm-cli upgrade --dry-run       # 预览哪些插件可升级
dm-cli upgrade                 # 升级全部有更新的插件
dm-cli upgrade plugin1 plugin2 # 仅升级指定插件
```

`update`（别名 `up`）将可用版本或 Git 提交号写入插件目录的清单。已安装的程序在 `upgrade` 时替换。直接执行 `upgrade` 时，缺少索引或索引超过 24 小时的来源会自动刷新。固定提交会跳过。当前项目从本地 Cargo 工作区安装，管理器本体随本地构建更新。

| 安装来源 | 更新依据 |
| --- | --- |
| GitHub 默认分支 | 比较已安装的提交与远端 HEAD。升级时用原来的包和二进制目标编译指定提交。 |
| GitHub 固定提交 | 保留 `--rev` 固定的版本。要换提交，使用 `install --github OWNER/REPO --rev COMMIT --replace`。 |
| 本地可执行文件 | 读取原安装路径的插件 ID 和版本，按语义化版本比较，包含 `1`、`1.2` 这样的简写。将新版程序放回该路径即可检查和升级。 |
| 内置目录项 | 随管理器版本发布。 |

旧 GitHub 安装记录可能缺少提交号，首次升级会重新编译并记录当前提交。如果旧记录未保存多目标仓库的构建选项，可通过 `install --replace` 重新指定。批量升级会逐个处理，单个失败会保留其原安装并继续处理其余插件。

## 配置和日志

首次使用管理命令会生成 `config.toml`。运行 `dm-cli config` 查看当前配置文件、插件目录及日志文件的绝对路径。相对路径均以配置文件所在目录为基准。

```toml
plugin_dir = "."

[log]
file = "logs/dm-cli.log"
level = "info"
```

`info` 记录操作结果和错误，`error` 仅记录错误，`off` 关闭文件日志。修改配置后下次调用即生效。`plugin_dir` 指向包含插件清单和二进制文件的目录；切换这个值会切换管理的插件集合。

## 编写 Rust 插件

[日志统计示例](examples/log-levels/src/main.rs) 是一个可独立编译的 Rust 程序，演示了不连接数据库的运维功能。管理器安装插件时会以 `--dameng-plugin-info` 参数启动程序。插件需支持离线响应，将以下格式的 UTF-8 TOML 写入标准输出，并以状态码 0 退出。

```toml
api_version = 1
id = "log-levels"
name = "日志级别统计"
description = "按行统计含 ERROR 或 WARN 级别标记的日志"
version = "0.1.0"
```

ID 以小写字母或数字开头，可包含连字符和下划线。同一插件发布新版本时保留 ID。需要访问 DM8 的插件可以自行引入 Rust 数据库驱动。

## 内置插件目录

| ID | 功能 |
| --- | --- |
| `instance` | 实例版本、启动时间和运行状态 |
| `sessions` | 按会话状态统计连接数 |
| `tablespaces` | 表空间名称、状态和文件数 |
| `user-tables` | 当前用户的表名 |

管理目录默认为 `~/.config/dameng_cli`，支持 `XDG_CONFIG_HOME`。可以用 `DAMENG_CLI_HOME` 或优先级更高的 `--home <目录>` 覆盖。旧自定义 SQL 定义保存在原 `catalog.toml`，如需继续使用，请将逻辑移入 Rust 程序再安装。
