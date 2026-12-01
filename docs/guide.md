---
layout: default
title: 开发第一个 dm 插件
---

# 开发第一个 dm 插件

`dm` 管理独立的 Rust 可执行文件。插件自己处理业务参数、读取配置并连接数据库。管理器通过一个离线参数 `--dameng-plugin-info` 读取插件身份。全新安装的插件列表为空，只有安装成功的程序才会出现在列表中。

本教程编写一个统计达梦日志行数的插件，最后用 `dm show @example/log-lines` 验证安装。

## 1. 准备工具

安装 Rust 工具链并按[安装指南](install.md)准备好 `dm`，然后创建插件工程。

```sh
dm --version
cargo new --bin dm-log-lines
cd dm-log-lines
```

## 2. 实现元数据和业务入口

用以下代码替换 `src/main.rs`。程序只依赖 Rust 标准库。元数据分支在打开文件之前返回，因此安装时无需数据库、配置文件或日志样本。

```rust
use std::{
    env,
    error::Error,
    fs::File,
    io::{BufRead, BufReader},
};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let first = args.next().ok_or("用法：dm-log-lines <日志文件>")?;

    if first == "--dameng-plugin-info" {
        println!(
            r#"api_version = 1
id = "@example/log-lines"
name = "日志行数"
description = "统计一个 UTF-8 达梦日志文件的行数"
version = "{}""#,
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }

    if args.next().is_some() {
        return Err("请指定一个日志文件".into());
    }
    let mut count = 0u64;
    for line in BufReader::new(File::open(first)?).lines() {
        line?;
        count += 1;
    }
    println!("{count}");
    Ok(())
}
```

### 协议 v1 的五个必填字段

成功时输出一份 UTF-8 TOML 文档或 JSON 对象到标准输出并返回退出码 0。管理器接受两种格式，字段名相同。字段位于顶层。把诊断和日志写入标准错误，以便管理器解析标准输出。

| 字段 | TOML 类型 | 作者需要提供的值 |
| --- | --- | --- |
| `api_version` | 整数 | 协议版本，当前填 `1`。 |
| `id` | 字符串 | 全局安装标识，使用 `@作者名/插件名`。两段分别匹配 `^[a-z0-9][a-z0-9_-]*$`。发布新版时沿用原 ID。 |
| `name` | 字符串 | 插件在列表中的名称，支持中文。 |
| `description` | 字符串 | 一句话说明插件的业务用途。 |
| `version` | 字符串 | 插件发布版本，建议采用 Cargo 包版本，例如 `"0.1.0"`。本地文件升级按语义化版本比较。 |

`name`、`description`、`version` 必须含有非空白字符，且不能含换行符或制表符等控制字符。管理器会把程序复制到自己的目录，因此元数据入口应能从任意工作目录执行。

可选顶层字段 `command` 指定执行命令名。例如，`id = "@example/log-lines"` 配合 `command = "count-lines"`，安装后通过 `dm count-lines sample.log` 调用。省略 `command` 时使用 `dm log-lines sample.log`。命令名以 ASCII 字母或数字开头，后续也可以使用 `.`、`_`、`-` 和 `+`。

可选顶层字段 `example` 是一行示例参数文本，例如 `example = "sample.log"`。只填写命令名后面的参数，路径含空格时带上所需引号。安装或恢复成功后，管理器会拼上本机的实际执行名。通过 `--as count` 安装的插件会显示 `dm count sample.log`。可以填写 `"--help"`，前提是插件自己实现了该参数。

### 声明配置和生命周期钩子

插件可以在工程根目录维护一份 `dm-plugin.toml`，在元数据分支用 `print!("{}", include_str!("../dm-plugin.toml"))` 返回完整内容。这样每个版本的声明随程序一起发布，本地、Release 和离线安装使用相同协议。也可以用代码直接输出 TOML 或 JSON。以下是一份完整声明：

```toml
api_version = 1
id = "@example/log-lines"
name = "日志行数"
description = "统计达梦日志文件行数"
version = "0.1.0"
example = "sample.log"
hooks = ["pre_install", "post_install"]

[config.encoding]
description = "读取日志文件时使用的编码"
default = "UTF-8"
```

`hooks` 和 `config` 均可省略。`dm show @example/log-lines --format json` 将同一份插件详情输出为 JSON，默认输出 TOML。详情展示声明的配置项，每项包含必填的 `description` 和可选的 TOML 默认值 `default`。插件负责读取用户配置、应用默认值和校验实际值。声明会出现在插件详情中，请只填写可公开的说明和默认值。

| 操作 | 提交前 | 提交后 | 执行程序 |
| --- | --- | --- | --- |
| 首次安装或恢复 | `pre_install` | `post_install` | 待安装的版本 |
| 升级、覆盖安装或恢复时替换 | `pre_upgrade` | `post_upgrade` | 新版本 |
| 移除 | `pre_remove` | `post_remove` | 被移除的版本 |

管理器只调用已声明的钩子，直接执行 `插件程序 --dameng-plugin-hook <钩子名>`。在插件的参数解析中处理此入口，例如接在上例的元数据分支之后：

```rust
if first == "--dameng-plugin-hook" {
    match args.next().and_then(|arg| arg.into_string().ok()).as_deref() {
        Some("pre_install") => { /* 检查插件运行所需条件 */ }
        Some("post_install") => {
            let dir = env::var_os("DM_PLUGIN_DATA_DIR").ok_or("缺少插件数据目录")?;
            std::fs::create_dir_all(dir)?;
        }
        _ => return Err("未知钩子".into()),
    }
    return Ok(());
}
```

钩子进程可读取 `DM_PLUGIN_ID`、`DM_PLUGIN_VERSION` 和 `DM_PLUGIN_DATA_DIR`（插件专属目录，由插件按需创建）。升级时另有 `DM_PLUGIN_PREVIOUS_VERSION`。钩子可以运行 `dm show` 或 `dm config`。同一插件的安装、升级和移除互斥。更新索引、升级预览和重复恢复相同内容均跳过钩子。

每个钩子限时 60 秒，非零退出或超时会使本次命令报错。前置钩子失败时保留原安装状态。后置钩子运行时目录变更已经提交，报错会明确显示已安装或已移除。钩子自身写入的数据由插件管理，初始化和迁移逻辑应可安全重试。安装只复制可执行文件，钩子所需资源也应随程序提供。

## 3. 验证业务行为和安装结果

以下命令适用于 macOS 或 Linux。在插件工程根目录构建并运行示例：

```sh
cargo generate-lockfile
cargo build --release --locked
plugin=target/release/dm-log-lines
"$plugin" --dameng-plugin-info
printf '数据库启动\n监听就绪\n' > sample.log
"$plugin" sample.log
```

业务调用应输出 `2`。接下来用一个隔离的管理目录检查安装：

```sh
plugin_home=$(mktemp -d)
dm --home "$plugin_home" install "$plugin"
dm --home "$plugin_home" list
dm --home "$plugin_home" show @example/log-lines
```

列表中应只有 `@example/log-lines`，来源为 `file`。`show` 应显示上述五个字段和本地来源路径。缺少字段、元数据混入日志或程序退出码非零时，安装会失败。

## 4. 验证下一版可以升级

将 `Cargo.toml` 中的包版本由 `0.1.0` 改为 `0.1.1`，在同一目录重新编译。普通构建会同步锁文件，输出文件仍在原安装来源路径。继续在上一步的终端中运行：

```sh
cargo build --release
dm --home "$plugin_home" update
dm --home "$plugin_home" upgrade --dry-run @example/log-lines
dm --home "$plugin_home" upgrade @example/log-lines
dm --home "$plugin_home" show @example/log-lines
dm --home "$plugin_home" remove @example/log-lines
```

预览应显示 `0.1.0 → 0.1.1`，实际升级后 `show` 应显示 `0.1.1`。卸载后再次执行 `list`，插件列表应为空。

## 5. 交付给其他人

将 `Cargo.toml`、`Cargo.lock`、`src/` 和业务命令说明提交到独立的 GitHub 仓库。使用者可以运行 `dm install --github OWNER/REPO` 从源码安装。需要分发二进制时，可通过 GitHub Release 提供按操作系统和架构构建的文件，下载者执行 `dm install <文件路径>`。

GitHub 默认分支安装按提交号检查更新，指定 `--rev` 的安装会固定提交。多包仓库用 `--package` 和 `--bin` 选出一个程序。详细步骤及可复用工作流见[GitHub 发布指南](github.md)。另有一个带完整业务参数说明的[日志统计插件示例](https://github.com/guangl/dm-cli/tree/main/examples/log-levels)。
