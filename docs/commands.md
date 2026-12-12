---
layout: default
title: dm 命令与参数
---

# dm 命令与参数


`dm [--home DIR] [--log-level LEVEL] [命令]`。直接输入 `dm` 可查看命令和用途。空列表会提示如何安装第一个插件。尖括号表示必填值，方括号表示可省略，示例中的 `OWNER/REPO` 和 `COMMIT` 需要换成具体仓库和提交。

短名安装、首次运行的安装示例和按安装状态显示的搜索结果适用于 v0.2.3 及更高版本。使用 v0.2.2 时请用完整 ID 安装，例如 `dm install @guangl/sqllog2db`。指定插件 Release 标签需要使用 `dm help install` 中列出 `--tag` 的版本。

| 命令 | 参数和行为 |
| --- | --- |
| `dm <命令名> [参数...]` | 运行提供该命令的插件，例如 `dm dm-database-upgrade-remind --help`。执行名重名时列出冲突 ID，提示改名并返回非零。 |
| `dm run <命令名或完整 ID> [参数...]` | 按命令名或完整 ID 执行。两种写法都会检查该插件的本地执行名是否唯一。 |
| `dm rename <执行名或完整 ID> <新命令名>`、`dm rename <执行名或完整 ID> --reset` | 设置本地执行名，或恢复当前版本声明的命令名。 |
| `dm list` | 列出已安装的插件，显示 ID、来源类别、版本、名称、说明和执行命令。 |
| `dm search [关键词 ...]` | 在随管理器发布的插件目录中按用途、ID、仓库名或关键词搜索，多个词须全部匹配。省略关键词列出全部条目，未安装时显示安装命令，已安装时显示本机帮助命令。执行名冲突时提示用完整 ID 查看详情。可离线查询。 |
| `dm show <执行名或完整 ID> [--format toml\|json]` | 输出插件身份、安装来源及已声明的配置和钩子。默认格式为 TOML。 |
| `dm install <短名或完整 ID> [--tag TAG] [--as 命令名] [--replace]` | 例：`dm install sqllog2db`。同名本地文件优先，目录短名重名时须指定完整 ID。安装对应仓库指定的 Release 并核对插件 ID，省略标签时获取最新 Release。默认仓库为 `作者名/插件名`，`@guangl/dm-database-upgrade-remind` 和 `@guangl/sqllog2db` 分别对应 `guangl/dm-database-upgrade-remind` 和 `guangl/dm-database-sqllog2db`。 |
| `dm install <FILE> [--replace]` | 复制当前平台的插件可执行文件，调用其元数据入口，并以插件返回的 ID 登记。 |
| `dm install --github <OWNER/REPO> [--rev COMMIT] [--package PACKAGE] [--bin BIN] [--replace]` | 通过 Cargo 从 GitHub 编译并安装一个插件。 |
| `dm install --release OWNER/REPO [--tag TAG] [--replace]` | 用 curl 从公开仓库下载本机程序，省略标签时安装最新 Release。 |
| `dm download --release <仓库或插件> [--tag TAG] [--target TRIPLE] --output FILE` | 支持仓库、完整 ID 和已安装插件的本机执行名。将校验后的插件可执行文件写到新文件，可为另一平台下载。 |
| `dm export FILE` | 将全部已安装插件导出为 TOML 清单。 |
| `dm restore FILE [--files-dir DIR] [--replace]` | 按记录的 Git 提交、Release 标签或本地来源恢复。`--files-dir` 指定本地来源文件目录，相对路径为 `@作者名/插件名`。 |
| `dm export --bundle DIR` | 在新目录中写入管理器、清单、插件可执行文件和 SHA256SUMS。 |
| `dm export --bundle DIR --target TRIPLE [--plugin ID ...] [--manager FILE]` | 打包目标平台管理器和指定 Release 插件。已安装插件也可使用本机执行名。每项单独加 `--plugin`，省略时选中全部已安装插件。 |
| `dm install --offline DIR [--replace]` | 从同平台的离线包安装全部插件，保留各自的安装来源。 |
| `dm update`、`dm up` | 刷新全部已登记自定义插件的来源索引。用法中没有 ID 参数。 |
| `dm upgrade [-n] [插件 ...]` | 升级选定插件，省略 ID 时处理全部自定义插件。可指定多个执行名或完整 ID。 |
| `dm rollback <执行名或完整 ID>` | 使用本机保留的上一版插件程序和安装来源，沿用当前本地执行名。成功回退一次后，下一次替换会建立新的回退记录。 |
| `dm config` | 打印当前配置文件、插件目录、DuckDB 文件、日志文件及日志级别。首次使用管理命令时生成默认配置。 |
| `dm remove <执行名或完整 ID>` | 移除已安装的自定义插件及管理器保存的程序副本。 |
| `dm help [命令]` | 查看总帮助或指定子命令的帮助，例如 `dm help install`。 |

Release 安装和下载优先匹配目标三元组。仅在 `aarch64-unknown-linux-gnu` 缺包时，才会选择 `aarch64-unknown-linux-musl` 包；发布者应为该目标提供静态链接的 Linux ARM64 程序。候选包不唯一或校验失败时终止操作。SHA-256 始终针对实际选中的文件。

## 选项

| 适用范围 | 参数 | 值、默认值和效果 |
| --- | --- | --- |
| 全局 | `--home <DIR>` | 指定配置根目录，可放在子命令前后。优先于 `DAMENG_CLI_HOME`。省略两者时使用 XDG 配置、数据和状态目录。 |
| 全局 | `--log-level <LEVEL>` | 仅对本次命令覆盖配置中的文件日志级别，支持 `off`、`error`、`warn`、`info`、`debug`、`trace`。 |
| 顶层及管理子命令 | `-h, --help` | 显示当前命令的用法并退出。 |
| 顶层 | `-V, --version` | 显示管理器版本。插件版本用 `show <执行名或完整 ID>` 查看。 |
| `install` | `<文件路径、短名或完整 ID>`、`--github <仓库>`、`--release <仓库>`、`--offline <目录>` | 四种来源选择一种。仓库接受 `OWNER/REPO`、GitHub HTTPS 地址及其 `.git` 形式。 |
| Release 安装和下载 | `--tag <TAG>` | 按仓库发布的标签选版本，如 `dm install @guangl/sqllog2db --tag v4.0.0`。省略时选最新 Release。`dm show` 可核对已安装的标签，后续 `dm upgrade` 仍跟踪最新 Release。 |
| GitHub 安装 | `--rev <COMMIT>` | 固定到 Cargo 实际构建的完整提交 SHA。即使传入分支引用，导出和恢复也使用该次构建的提交。旧清单若只记录了可移动的引用，请从原机器导出离线包恢复。省略此选项时跟踪默认分支的 HEAD。 |
| GitHub 安装 | `--package <PACKAGE>` | 指定 Cargo 工作区中的包名，取自该包的 `Cargo.toml`。 |
| GitHub 安装 | `--bin <BIN>` | 指定 Cargo 二进制目标名，适用于一个包提供多个程序。最终需要选出一个程序。 |
| `show <执行名或完整 ID>` | `--path` | 输出已安装插件的可执行文件绝对路径。可用 `"$(dm show @guangl/dm-database-upgrade-remind --path)" --help` 调用托管程序。 |
| `config` | `--path <config\|plugins\|data\|log>` | 输出选定项目的绝对路径。config 和 log 为文件，plugins 和 data 为目录。 |
| `install` | `--replace` | 替换已有的同 ID 自定义插件，并登记本次来源和构建选项。默认遇到重复 ID 会报错。 |
| `upgrade` | `-n, --dry-run` | 无参数预览逐项显示可升级项及错误，汇总已是最新、固定提交和来源版本较旧的数量。指定插件时逐项显示版本详情。预览按需刷新索引。默认直接执行升级。 |

安装本地二进制需要可执行文件与本机系统和架构匹配；从 GitHub 构建还需要 Git、Cargo 和 Rust 工具链。管理器目录中的 `config.toml` 支持 `plugins_dir`、`data_dir`、`log.file`、`log.level`，兼容旧版的 `plugin_dir`。插件的更新比较规则、日志级别和配置样例见[项目说明](https://github.com/guangl/dameng-cli/blob/main/README.md)。

插件可通过元数据声明一条用法示例。安装或恢复成功后，示例使用本机实际执行名，包括通过 `--as` 指定或覆盖安装时保留的名称。旧插件省略示例时，来自目录中对应仓库的插件会提示已知用法，其他插件会提示通过 `dm show <本机执行名>` 查看详情。

## PowerShell 7

在 Windows 上，`dm` 在 PATH 中时可直接运行。用 `&` 调用 `dm show --path` 返回的程序。路径和完整插件 ID 都可以用单引号括起来。

```powershell
dm install '.\工具目录\log-levels.exe'
dm show log-levels
& (dm show log-levels --path) --help
$LASTEXITCODE
```

如果旧终端使用系统代码页，在变量中读取的中文路径可能显示乱码。先在当前 PowerShell 会话切换为 UTF-8，再读取路径。

```powershell
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$pluginPath = dm show log-levels --path
```

要启用 Tab 补全，在当前 PowerShell 7 会话运行下面的代码。要在打开新会话时自动启用，将同一段代码加入 `$PROFILE`。

```powershell
$env:DM_COMPLETE = 'powershell'
try {
    dm | Out-String | Invoke-Expression
} finally {
    Remove-Item Env:\DM_COMPLETE
}
```

输入 `dm install sq` 后按 Tab 可补全为 `sqllog2db`。输入 `dm rename ` 后按 Tab 可选择已安装插件的本机执行名。

## 从安装到升级

以下示例使用一个名为 `log-levels` 的独立插件仓库。

```sh
dm install --github OWNER/log-levels
dm show log-levels
dm upgrade -n log-levels
dm upgrade log-levels
dm remove log-levels
```

执行名重名时，`show`、`upgrade`、`remove`、`rename` 和 `rollback` 会列出候选 ID。用完整 ID 可以直接管理指定插件。升级时自动刷新缺失或已满 24 小时的索引，需要立即检查全部来源时用 `dm update`。

从本地文件安装的插件通过同一个来源路径检查新版；GitHub 默认分支安装通过提交号检查新版；固定提交会跳过自动升级。批量操作中个别插件失败时，其余插件仍会处理，命令最终返回非零状态。

恢复时会核对 Git 固定提交和 `build.revision`，允许匹配的缩写和大小写不同的十六进制哈希。跨平台恢复本地插件时，可用 `--files-dir` 指定本机程序目录。

## 输出与排错

按终端提示查找原因、修复步骤及重试前的状态检查，见[退出码与报错排查](errors.md)。

成功的管理操作返回 0。参数缺失或组合无效时，命令返回 2，可用 `dm help <命令>` 核对语法。插件查找、编译、元数据校验、文件读写等运行错误通常返回 1。诊断信息写入标准错误；使用 `dm config` 查找操作日志。

| 情况 | 处理方式 |
| --- | --- |
| 已安装同一 ID | 常规升级使用 `dm upgrade`。主动更换文件、来源或固定提交时使用 `install ... --replace`。 |
| 提示需要一个插件程序 | 用 `--package`、`--bin` 选择 Cargo 构建目标。管理器显示的插件 ID 以程序返回的元数据为准。 |
| 本地来源文件消失 | 把新版程序放回原路径，或用 `install 新路径 --replace` 登记新的来源。 |
| 安装时提示元数据无效 | 直接执行 `./插件 --dameng-plugin-info`，核对退出码、UTF-8 编码、TOML 或 JSON 对象的语法以及五个必填字段。 |

插件名后面的参数和标准输入、标准输出、标准错误直接传给插件，退出状态由插件决定。管理器的 `--home`、`--log-level` 应放在插件名之前。安装及更新时，每次插件元数据探测限时 5 秒。批量更新遇到超时会报告插件 ID 并继续处理其他插件。替换恢复的插件会清空旧索引，下次更新时按恢复后的来源检查。


### 多个插件提供同一个命令

假设 `@alice/log-tools` 和 `@bob/scanner` 都声明了 `command = "scan"`。每次通过 `dm scan`、`dm run scan` 或完整 ID 尝试执行时，管理器都会列出两个 ID 并退出。只需给其中一个插件换个名字。

```sh
dm rename @bob/scanner scan-b
dm scan --help
dm scan-b --help
```

安装时可用 `--as scan-b` 直接指定本地执行名。`dm list` 显示实际执行名。升级和覆盖安装会保留本地命名。`dm rename @bob/scanner --reset` 恢复插件声明的命令名。

通过 `--as` 或 `rename` 设置的别名由该插件独占。如果安装、升级、恢复、回退或 `--reset` 会占用另一个插件的别名，命令会列出双方的 ID 并中止。可以先用 `dm rename` 调整别名，或在安装新插件时指定其他执行名。旧版本留下的别名冲突会阻止导出，请先用 `dm rename` 解决冲突。同一次恢复中可以交换别名。两个插件声明了相同的默认命令时，仍可同时安装，执行前需为其中一个改名。插件与内置命令（如 `list`）重名时，`dm list` 继续执行管理器命令，该插件需要改名才能通过管理器运行。
