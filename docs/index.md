---
layout: default
title: 开发第一个 dm-cli 插件
---

# 开发第一个 dm-cli 插件

`dm-cli` 管理独立的 Rust 可执行文件。插件自己处理业务参数、读取配置并连接数据库。管理器通过一个离线参数 `--dameng-plugin-info` 读取插件身份。全新安装的插件列表为空，只有安装成功的程序才会出现在列表中。

本教程编写一个统计达梦日志行数的插件，最后用 `dm-cli show dm-log-lines` 验证安装。[命令参考](commands.md) · [GitHub 发布指南](github.md) · [项目源码](https://github.com/guangl/dm-cli)

## 1. 准备工具

准备 Git、Rust 和 C++ 编译工具链。以下命令从 GitHub 安装管理器，构建时会编译内嵌的 DuckDB。已有 `dm-cli` 的开发者可以直接创建插件工程。

```sh
cargo install --git https://github.com/guangl/dm-cli --locked --bin dm-cli dm-cli
dm-cli --version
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
id = "dm-log-lines"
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

成功时将一份 UTF-8 TOML 文档写到标准输出并返回退出码 0。字段位于顶层。把诊断和日志写入标准错误，以便管理器解析标准输出。

| 字段 | TOML 类型 | 作者需要提供的值 |
| --- | --- | --- |
| `api_version` | 整数 | 协议版本，当前填 `1`。 |
| `id` | 字符串 | 全局安装标识，匹配 `^[a-z0-9][a-z0-9_-]*$`。发布新版时沿用原 ID。 |
| `name` | 字符串 | 插件在列表中的名称，支持中文。 |
| `description` | 字符串 | 一句话说明插件的业务用途。 |
| `version` | 字符串 | 插件发布版本，建议采用 Cargo 包版本，例如 `"0.1.0"`。本地文件升级按语义化版本比较。 |

`name`、`description`、`version` 必须含有非空白字符，且不能含换行符或制表符等控制字符。管理器会把程序复制到自己的目录，因此元数据入口应能从任意工作目录执行。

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
dm-cli --home "$plugin_home" install "$plugin"
dm-cli --home "$plugin_home" list
dm-cli --home "$plugin_home" show dm-log-lines
```

列表中应只有 `dm-log-lines`，来源为 `file`。`show` 应显示上述五个字段和本地来源路径。缺少字段、元数据混入日志或程序退出码非零时，安装会失败。

## 4. 验证下一版可以升级

将 `Cargo.toml` 中的包版本由 `0.1.0` 改为 `0.1.1`，在同一目录重新编译。普通构建会同步锁文件，输出文件仍在原安装来源路径。继续在上一步的终端中运行：

```sh
cargo build --release
dm-cli --home "$plugin_home" update
dm-cli --home "$plugin_home" upgrade --dry-run dm-log-lines
dm-cli --home "$plugin_home" upgrade dm-log-lines
dm-cli --home "$plugin_home" show dm-log-lines
dm-cli --home "$plugin_home" remove dm-log-lines
```

预览应显示 `0.1.0 → 0.1.1`，实际升级后 `show` 应显示 `0.1.1`。卸载后再次执行 `list`，插件列表应为空。

## 5. 交付给其他人

将 `Cargo.toml`、`Cargo.lock`、`src/` 和业务命令说明提交到独立的 GitHub 仓库。使用者可以运行 `dm-cli install --github OWNER/REPO` 从源码安装。需要分发二进制时，可通过 GitHub Release 提供按操作系统和架构构建的文件，下载者执行 `dm-cli install <文件路径>`。

GitHub 默认分支安装按提交号检查更新，指定 `--rev` 的安装会固定提交。多包仓库用 `--package` 和 `--bin` 选出一个程序。详细步骤及可复用工作流见[GitHub 发布指南](github.md)。另有一个带完整业务参数说明的[日志统计插件示例](https://github.com/guangl/dm-cli/tree/main/examples/log-levels)。
