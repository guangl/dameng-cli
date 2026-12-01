# 达梦数据库 Rust 插件管理器

`dm-cli` 提供内置插件目录，并管理独立编译的 Rust 插件程序。运行 `cargo install --path . --locked` 安装管理器，安装后，在任意目录运行 `dm-cli` 即可查看插件列表。

| 使用场景 | 文档 |
| --- | --- |
| 查找命令、参数、默认行为和退出码 | [dm-cli 命令参考](docs/commands.md) |
| 为独立 Rust 插件编写使用说明 | [log-levels 命令与参数示例](examples/log-levels/README.md) |
| 建立 GitHub 仓库、验证 PR、发布二进制和升级 | [GitHub 仓库与发布流程](docs/github.md) |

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

`update`（别名 `up`）将可用版本或 Git 提交号写入插件目录的 DuckDB 数据库。已安装的程序在 `upgrade` 时替换。直接执行 `upgrade` 时，缺少索引或索引超过 24 小时的来源会自动刷新。固定提交会跳过。当前项目从本地 Cargo 工作区安装，管理器本体随本地构建更新。

| 安装来源 | 更新依据 |
| --- | --- |
| GitHub 默认分支 | 比较已安装的提交与远端 HEAD。升级时用原来的包和二进制目标编译指定提交。 |
| GitHub 固定提交 | 保留 `--rev` 固定的版本。要换提交，使用 `install --github OWNER/REPO --rev COMMIT --replace`。 |
| 本地可执行文件 | 读取原安装路径的插件 ID 和版本，按语义化版本比较，包含 `1`、`1.2` 这样的简写。将新版程序放回该路径即可检查和升级。 |
| 内置目录项 | 随管理器版本发布。 |

旧 GitHub 安装记录可能缺少提交号，首次升级会重新编译并记录当前提交。如果旧记录未保存多目标仓库的构建选项，可通过 `install --replace` 重新指定。批量升级会逐个处理，单个失败会保留其原安装并继续处理其余插件。

## 配置和日志

与 Neovim 的目录习惯一致，配置、用户数据和运行状态分别使用 XDG 的 config、data、state 根目录。运行 `dm-cli config` 可查看本机的生效路径。下表是没有设置覆盖项时的 macOS 和 Linux 路径。

| 内容 | 位置 |
| --- | --- |
| 管理器配置 | `~/.config/dm-cli/config.toml` |
| 已安装插件的可执行文件 | `~/.local/share/dm-cli/plugins/` |
| 插件数据库与锁文件 | `~/.local/share/dm-cli/data/` |
| 管理器操作日志 | `~/.local/state/dm-cli/dm-cli.log` |

管理器本身由 Cargo 安装，通常位于 `~/.cargo/bin/dm-cli`。各根目录可通过 `XDG_CONFIG_HOME`、`XDG_DATA_HOME` 和 `XDG_STATE_HOME` 调整。插件可以用 `dm-cli config --path data` 获取有效数据目录，在其下以插件 ID 建子目录。例：升级评审插件的快照位于 `data/dm-upgrade-remind/versions.duckdb`。

配置文件允许单独指定 `plugins_dir`（可执行文件所在目录）、`data_dir`（数据库和锁所在目录）及 `log.file`。相对路径以配置文件所在目录为基准。日志级别 `info` 记录操作结果和错误，`error` 仅记录错误，`off` 关闭文件日志。

```sh
dm-cli config --path config
dm-cli config --path plugins
dm-cli config --path data
dm-cli config --path log
```

**已有安装。** 如果新版默认配置尚未建立、旧 `~/.config/dameng_cli/config.toml` 仍存在，管理器会继续使用旧配置。旧键 `plugin_dir` 指向原存储根，其中 `bin/` 存插件，`plugins.duckdb` 存索引。显式指定 `--home DIR` 或 `DAMENG_CLI_HOME` 可继续使用这种独立布局。迁移已安装插件时，应在管理器停止写入后一起复制数据库、它引用的程序和自定义配置，核对 `list`、`show` 的结果后再处理旧副本。新旧数据格式相同。

## 用 DuckDB 查询插件

`dm-cli config` 显示插件数据库的绝对路径。首次列出或管理插件时，程序会创建 `plugins.duckdb`，在同一个事务中登记内置目录项并迁入已有的 `catalog-v2.toml`。迁移保留旧文件作为备份；之后增删、升级和刷新索引均写入 DuckDB。可执行文件保存在 `dm-cli config --path plugins` 指向的目录。

`plugins` 表每个插件一行，主键是 `id`。可直接用 DuckDB CLI 打开默认位置：

```sh
duckdb -readonly "$(dm-cli config --path data)/plugins.duckdb"
```

```sql
SELECT id, name, version, origin, source FROM plugins ORDER BY origin, id;

SELECT id, revision AS installed_commit, latest AS indexed_commit,
       to_timestamp(checked_at) AS last_checked
FROM plugins
WHERE origin = 'github'
ORDER BY id;
```

`origin` 可取 `builtin`、`github` 或 `file`。`api_version`、`description` 来自插件协议，`executable` 为管理器保存的文件名。`revision`、`package`、`bin` 记录 GitHub 构建选项。`latest` 保存已探测的提交号或本地版本号，`checked_at` 是 Unix 秒。缺省字段为 SQL NULL。

只读查询可以共存。运行安装、移除或刷新等写入命令前，请先退出外部 DuckDB 会话，释放数据库文件锁。管理器自身用文件锁协调进程，探测插件和编译期间会释放数据库连接。默认发布构建内嵌 DuckDB，引擎随管理器安装；上述交互式 SQL 示例使用单独的 DuckDB CLI。

## Rust 插件适配协议 v1

插件交付为独立的 Rust 可执行文件。给现有程序增加一个 `--dameng-plugin-info` 参数，在加载业务配置、连接数据库或要求用户输入之前处理它。管理器会把程序复制到自己的目录再调用，因此这个入口应能在任意工作目录下离线运行。

收到该参数时，把一份 UTF-8 编码的 TOML 文档写到标准输出，成功后以退出码 0 结束。诊断信息写到标准错误；失败时返回非零退出码。以下五个字段均位于 TOML 顶层，且全部必填。

| 字段 | TOML 类型 | 约束与用途 |
| --- | --- | --- |
| `api_version` | 整数 | 协议版本，当前取值为 `1`。 |
| `id` | 字符串 | 插件的唯一标识，匹配 `^[a-z0-9][a-z0-9_-]*$`。同一插件升级时保持不变。内置保留 ID 为 `instance`、`sessions`、`tablespaces`、`user-tables`。 |
| `name` | 字符串 | 供列表展示的名称，可使用中文。 |
| `description` | 字符串 | 一句话描述插件的用途，可使用中文。 |
| `version` | 字符串 | 插件自身的发布版本。建议直接取 Cargo 包版本，如 `"1.2.3"`。本地二进制升级按语义化版本比较，也接受 `"1"`、`"1.2"` 这样的纯数字简写。 |

`name`、`description` 和 `version` 均须包含非空白字符，并且不能含换行、制表符等控制字符。管理器自行记录来源、安装路径、Git 提交和更新索引。

下面的 Rust 片段可以放在现有 `main` 函数开头（示例假设 `main` 返回 `()`）。更改包版本后重新编译，输出的 `version` 会自动更新。

```rust
if std::env::args_os().nth(1).as_deref()
    == Some(std::ffi::OsStr::new("--dameng-plugin-info"))
{
    println!(
        r#"api_version = 1
id = "log-levels"
name = "日志级别统计"
description = "按行统计达梦日志中的错误和警告"
version = "{}""#,
        env!("CARGO_PKG_VERSION")
    );
    return;
}
```

**发布方式。** 本地安装提供适用于目标操作系统和 CPU 架构的可执行文件。若要通过 `upgrade` 更新，将同一 ID、较高版本的程序放回原安装路径。GitHub 源码安装需要可通过 `cargo install --git` 构建的二进制 crate；工作区可用 `--package`、`--bin` 选定一个程序。GitHub 默认分支按提交检测更新，显式固定的 `--rev` 会跳过自动升级。

**适配验收。** 以下命令从管理器仓库根目录编译示例，使用临时插件目录验证安装、元数据读取与更新预览。应看到 ID 为 `log-levels`，且刚安装的版本已是最新。[完整 Rust 示例](examples/log-levels/src/main.rs)

```sh
cargo build --release --locked --manifest-path examples/log-levels/Cargo.toml
plugin=examples/log-levels/target/release/log-levels
"$plugin" --dameng-plugin-info
plugin_test_dir=$(mktemp -d)
dm-cli --home "$plugin_test_dir" install "$plugin"
dm-cli --home "$plugin_test_dir" show log-levels
dm-cli --home "$plugin_test_dir" update
dm-cli --home "$plugin_test_dir" upgrade --dry-run log-levels
```

## 内置插件目录

| ID | 功能 |
| --- | --- |
| `instance` | 实例版本、启动时间和运行状态 |
| `sessions` | 按会话状态统计连接数 |
| `tablespaces` | 表空间名称、状态和文件数 |
| `user-tables` | 当前用户的表名 |

旧自定义 SQL 定义保存在原 `catalog.toml`，如需继续使用，请将逻辑移入 Rust 程序再安装。
