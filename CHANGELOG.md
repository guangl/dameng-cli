# 更新日志

## 未发布

- 批量恢复在运行钩子时锁定保留的插件。导出前会提示修复旧版留下的别名冲突。
- 比较 Git 提交哈希时忽略字母大小写，符号引用仍区分大小写。
- 跨平台恢复时可用 `--files-dir` 指定本机程序，无需本机能识别原系统的绝对路径。

- 安装、升级、恢复、回退和重置命令名时，管理器会保护已设置的本地别名。插件声明的默认命令仍允许同名。
- 批量恢复会在提交前复查整批插件。准备期间或前置钩子运行期间，即使被跳过的插件发生了替换、删除或改名，本批变更也会中止。恢复多个插件时减少了重复打开数据库的次数。
- 切换程序前检查文件和执行权限。回退副本不可用时保留当前安装和回退记录。
- 导出和恢复会检查 Git 固定提交与构建记录是否一致。源码安装会在读取插件元数据前核对 Cargo 实际构建的提交。

## v0.2.4 · 2026-12-03

- 新增 Windows x64 管理器 `dm.exe`。可在 PowerShell 7 中安装管理器、使用 Tab 补全并运行原生 Windows 插件。[Windows 安装指南](docs/install.md#windows-x64-powershell-7)
- 新增管理器安装脚本，可按平台下载并校验最新 Release，或用 `--version` 和 `--bin-dir` 指定管理器标签和安装目录。[安装指南](docs/install.md)
- 安装和下载 Release 插件支持 `--tag`。例如 `dm install sqllog2db --tag v4.0.0` 可在新机器上复现已验证的插件版本。后续 `dm upgrade` 仍跟踪最新 Release。
- 加快已安装插件的命令查找和批量恢复。

## v0.2.3 · 2026-12-03

- 升级评审插件改名为 `@guangl/dm-database-upgrade-remind`。使用 `dm install @guangl/dm-database-upgrade-remind` 安装，使用 `dm dm-database-upgrade-remind --version` 核对版本。
- 系统错误现在显示错误码和处理建议。
- 管理器 Release 只附带三个平台的程序。安装脚本使用 GitHub 提供的 SHA-256 摘要校验下载。
- 首次运行 `dm` 会按用途列出插件，每项附一条可直接复制的安装命令。
- `dm search 日志` 会按本机安装状态显示下一步。已安装的插件使用本机执行名查看帮助；执行名冲突时，用完整 ID 查看详情。源码安装示例见 `dm help install`。
- 支持 `dm install sqllog2db` 按目录短名安装及 zsh 短名补全。同名本地文件优先，多个目录条目共用短名时会列出完整 ID。

## v0.2.2 · 2026-12-02

- **插件命名和管理**。按名称安装使用 `dm install @作者/插件名`。安装后，运行、查看、升级、回退、改名和卸载都可以使用本机短名。用 `dm rename logs --reset` 恢复插件声明的执行名。用 `dm rollback logs` 恢复上一次替换前的程序和安装来源，保留当前执行名。
- **查找和补全**。直接运行 `dm` 显示可用命令与用途。`dm search 日志` 可离线查询插件目录。zsh 启用补全后，安装时按 Tab 选择完整 ID，管理时选择本机执行名。安装或恢复成功后会显示下一条可用命令。
- **升级预览**。`dm upgrade -n` 逐项列出可升级的插件和检查错误，其余按状态计数。`dm upgrade -n <短名>` 显示指定插件的详情。
- **迁移和离线安装**。支持为指定目标平台打包管理器及 Release 插件。清单保留本机执行名，恢复前检查命名冲突。恢复时，同批插件可以在一个事务中替换程序并交换执行名。
- **插件开发**。元数据支持 TOML 和 JSON。插件可以声明执行名、用法示例、配置项，以及安装、升级和移除前后的钩子。

**从 v0.2.1 升级**：旧安装记录会自动补全作用域 ID，升级后用 `dm list` 核对完整 ID 和执行名。需要解析列表的脚本请显式调用 `dm list`。相较 v0.2.1，详细表格末尾增加了“命令”列。含本机执行名或待探测版本的 v3 离线包需要 dm 0.2.2 或更高版本。[安装与升级指南](docs/install.md) · [完整变更](https://github.com/guangl/dameng-cli/compare/v0.2.1...v0.2.2)

## v0.2.1 · 2026-12-01

在 Linux ARM64 GNU 平台安装或下载 Release 插件时，优先匹配 GNU 构建。缺少该构建时可以选用 ARM64 musl 包，并校验实际下载文件的 SHA-256。[版本发布](https://github.com/guangl/dameng-cli/releases/tag/v0.2.1)

## v0.2.0 · 2026-12-01

管理器命令由 `dm-cli` 改为 `dm`，增加 Linux ARM64 原生发布包。支持从 GitHub Release 安装预编译插件、导出和恢复清单，以及用离线包迁移安装。[版本发布](https://github.com/guangl/dameng-cli/releases/tag/v0.2.0)

## v0.1.1 · 2026-12-01

按 XDG 约定分开存放配置、插件数据和日志，兼容原管理目录。新增管理器 Release 安装指南和文档站导航。[版本发布](https://github.com/guangl/dameng-cli/releases/tag/v0.1.1)

## v0.1.0 · 2026-12-01

首次发布 Rust 插件管理器 `dm-cli`，支持从本地程序或 GitHub 源码安装独立插件，并查看、更新和移除已安装插件。[版本发布](https://github.com/guangl/dameng-cli/releases/tag/v0.1.0)
