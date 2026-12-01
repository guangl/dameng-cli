---
layout: default
title: dm-cli 命令与参数
---

# dm-cli 命令与参数

[插件开发教程](index.md) · [GitHub 发布指南](github.md)

`dm-cli [--home DIR] [命令]`。直接输入 `dm-cli` 等同于 `dm-cli list`。尖括号表示必填值，方括号表示可省略，示例中的 `OWNER/REPO` 和 `COMMIT` 需要换成具体仓库和提交。

| 命令 | 参数和行为 |
| --- | --- |
| `dm-cli list` | 列出已安装的插件，显示 ID、来源类别、版本、名称及说明。 |
| `dm-cli show <ID>` | 输出指定插件的 TOML 元数据。其中包含安装来源 `source`。 |
| `dm-cli install <FILE> [--replace]` | 复制当前平台的插件可执行文件，调用其元数据入口，并以插件返回的 ID 登记。 |
| `dm-cli install --github <OWNER/REPO> [--rev COMMIT] [--package PACKAGE] [--bin BIN] [--replace]` | 通过 Cargo 从 GitHub 编译并安装一个插件。 |
| `dm-cli update`、`dm-cli up` | 刷新全部已登记自定义插件的来源索引。用法中没有 ID 参数。 |
| `dm-cli upgrade [-n] [ID ...]` | 升级选定插件，省略 ID 时处理全部自定义插件。可指定多个 ID。 |
| `dm-cli config` | 打印当前配置文件、插件目录、DuckDB 文件、日志文件及日志级别。首次使用管理命令时生成默认配置。 |
| `dm-cli remove <ID>` | 移除已安装的自定义插件及管理器保存的程序副本。 |
| `dm-cli help [命令]` | 查看总帮助或指定子命令的帮助，例如 `dm-cli help install`。 |

## 选项

| 适用范围 | 参数 | 值、默认值和效果 |
| --- | --- | --- |
| 全局 | `--home <DIR>` | 指定配置根目录，可放在子命令前后。优先于 `DAMENG_CLI_HOME`。省略两者时使用 XDG 配置、数据和状态目录。 |
| 顶层及管理子命令 | `-h, --help` | 显示当前命令的用法并退出。 |
| 顶层 | `-V, --version` | 显示管理器版本。插件版本用 `show <ID>` 查看。 |
| `install` | `<FILE>` 或 `--github <仓库>` | 两者必选其一。`FILE` 是本地文件路径；仓库接受 `OWNER/REPO`、GitHub HTTPS 地址及其 `.git` 形式。 |
| GitHub 安装 | `--rev <COMMIT>` | 固定到指定提交，建议使用完整 SHA。省略则跟踪默认分支的 HEAD。 |
| GitHub 安装 | `--package <PACKAGE>` | 指定 Cargo 工作区中的包名，取自该包的 `Cargo.toml`。 |
| GitHub 安装 | `--bin <BIN>` | 指定 Cargo 二进制目标名，适用于一个包提供多个程序。最终需要选出一个程序。 |
| `show <ID>` | `--path` | 输出已安装插件的可执行文件绝对路径。可用 `"$(dm-cli show dm-upgrade-remind --path)" --help` 调用托管程序。 |
| `config` | `--path <config\|plugins\|data\|log>` | 输出选定项目的绝对路径。config 和 log 为文件，plugins 和 data 为目录。 |
| `install` | `--replace` | 替换已有的同 ID 自定义插件，并登记本次来源和构建选项。默认遇到重复 ID 会报错。 |
| `upgrade` | `-n, --dry-run` | 显示可升级项；预览时也会按需刷新索引。默认直接执行升级。 |

安装本地二进制需要可执行文件与本机系统和架构匹配；从 GitHub 构建还需要 Git、Cargo 和 Rust 工具链。管理器目录中的 `config.toml` 支持 `plugins_dir`、`data_dir`、`log.file`、`log.level`，兼容旧版的 `plugin_dir`。插件的更新比较规则、日志级别和配置样例见[项目说明](https://github.com/guangl/dm-cli/blob/main/README.md)。

## 从安装到升级

以下示例使用一个名为 `log-levels` 的独立插件仓库。

```sh
dm-cli install --github OWNER/log-levels
dm-cli show log-levels
dm-cli update
dm-cli upgrade --dry-run log-levels
dm-cli upgrade log-levels
dm-cli remove log-levels
```

从本地文件安装的插件通过同一个来源路径检查新版；GitHub 默认分支安装通过提交号检查新版；固定提交会跳过自动升级。批量操作中个别插件失败时，其余插件仍会处理，命令最终返回非零状态。

## 输出与排错

成功的管理操作返回 0。参数缺失或组合无效时，命令返回 2，可用 `dm-cli help <命令>` 核对语法。插件查找、编译、元数据校验、文件读写等运行错误通常返回 1。诊断信息写入标准错误；使用 `dm-cli config` 查找操作日志。

| 情况 | 处理方式 |
| --- | --- |
| 已安装同一 ID | 常规升级使用 `update` 和 `upgrade`。主动更换文件、来源或固定提交时使用 `install ... --replace`。 |
| 提示需要一个插件程序 | 用 `--package`、`--bin` 选择 Cargo 构建目标。管理器显示的插件 ID 以程序返回的元数据为准。 |
| 本地来源文件消失 | 把新版程序放回原路径，或用 `install 新路径 --replace` 登记新的来源。 |
| 安装时提示元数据无效 | 直接执行 `./插件 --dameng-plugin-info`，核对退出码、UTF-8 TOML 和五个字段。 |
