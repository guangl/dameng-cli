# 达梦数据库 Rust 插件管理器

[文档首页](https://guangl.github.io/dameng-cli/) · [更新日志](CHANGELOG.md) · [版本发布](https://github.com/guangl/dameng-cli/releases)

用 `dm` 可以按用途找到达梦数据库工具，安装后直接运行。在 Apple 芯片 Mac 或 x86_64、ARM64 的 GNU/Linux 上，运行以下命令下载、校验并安装管理器。

```sh
installer=$(curl -fsSL https://guangl.github.io/dameng-cli/install.sh) && sh -c "$installer"
```

安装成功后，在当前终端载入安装目录，再安装并运行 SQL 日志插件。

```sh
export PATH="$HOME/.cargo/bin:$PATH"
dm install sqllog2db
dm sqllog2db --help
```

在 **Windows x64 的 PowerShell 7** 中，选择包含 `dm-x86_64-pc-windows-msvc.exe` 的 Release。安装脚本会校验 SHA-256，并将 `dm.exe` 安装到当前用户的 `.cargo\bin` 目录。

```powershell
$installer = Invoke-RestMethod https://guangl.github.io/dameng-cli/install.ps1
& ([scriptblock]::Create($installer))
dm.exe --version
dm.exe list
```

v0.2.3 及更早的 Release 没有 Windows 发行文件。从当前源码安装见[安装指南](docs/install.md#windows-x64-powershell-7)，Tab 补全见[PowerShell 7 命令说明](docs/commands.md#powershell-7)。

运行 `dm search` 可查看可安装的插件，`dm list` 可查看本机安装的插件 ID、版本和来源。使用 Cargo 的用户也可以运行 `cargo install dameng-cli --locked` 安装管理器。

| 使用场景 | 文档 |
| --- | --- |
| 下载、校验和安装 dm | [安装管理器](docs/install.md) |
| 从零编写、验证和升级一个 Rust 插件 | [在线开发文档](https://guangl.github.io/dameng-cli/guide.html) · [仓库内阅读](docs/guide.md) |
| 查找命令、参数、默认行为和退出码 | [dm 命令参考](docs/commands.md) |
| 按退出码或终端报错查找解决步骤 | [退出码与报错排查](docs/errors.md) |
| 为独立 Rust 插件编写使用说明 | [log-levels 命令与参数示例](examples/log-levels/README.md) |
| 建立 GitHub 仓库、验证 PR、发布二进制和升级 | [GitHub 仓库与发布流程](docs/github.md) |

## zsh 补全

在 zsh 已运行 `compinit` 后加载补全。要在新终端中使用，可将这一行放进 `~/.zshrc` 的补全初始化之后。

```zsh
source <(DM_COMPLETE=zsh dm)
```

输入 `dm install ` 后按 Tab 可选目录中的完整插件 ID，输入短名前缀也可补全。输入 `dm `、`dm rollback ` 或 `dm rename ` 后按 Tab 可选本机执行名，包括自己设置的别名。

## 安装插件

第一次使用可以运行 `dm search` 查看插件目录，或用 `dm search 日志`、`dm search 升级 参数` 按用途查找。搜索使用随管理器发布的本地目录，未安装的条目显示 Release 安装命令，已安装的条目显示本机执行名和帮助命令。直接输入 `dm` 也能看到首个插件的安装示例。源码安装示例见 `dm help install`。

**从 GitHub 源码安装**需要 GitHub 仓库包含可由 Cargo 安装的 Rust 二进制 crate，以及本机 Rust 工具链。把下面的 `OWNER/REPO` 换成插件仓库，也支持完整的 GitHub HTTPS 地址。

```sh
dm install --github OWNER/REPO
dm install --github OWNER/REPO --rev COMMIT --package PACKAGE --bin BINARY
```

管理器调用 `cargo install --git` 编译，读取生成程序的插件信息，再将程序保存到插件目录。`--rev` 可固定提交。有多个包或程序目标时，用 `--package` 和 `--bin` 选择。

**从可执行文件安装**只需提供本平台的插件程序。管理器复制程序，安装后可以移动原始文件。以下示例从仓库根目录运行，可验证完整流程。

```sh
cargo build --release --manifest-path examples/log-levels/Cargo.toml
dm install examples/log-levels/target/release/log-levels
dm list
dm show log-levels
dm upgrade log-levels
dm remove log-levels
```

插件 ID 统一为 `@作者名/插件名`，由插件的 TOML 或 JSON 元数据声明。`show`、`upgrade`、`rollback`、`rename` 和 `remove` 都接受本机执行名，重名时可用完整 ID 选择插件。执行时用插件声明的命令，例如 `dm log-levels sample.log`。可选元数据字段 `command` 指定命令名，省略时取 ID 中斜杠后的部分。`dm list` 会列出命令名。多个插件使用同一个执行名时，每次调用都会列出冲突的完整 ID 并退出。例如两个插件都叫 `scan`，可以运行 `dm rename @bob/scanner scan-b`，再分别用 `dm scan` 和 `dm scan-b` 执行。安装时也可直接指定 `dm install @bob/scanner --as scan-b`。手动设置的别名受保护，其他插件不能占用该别名。`--github` 和 `--release` 的参数仍是 GitHub 仓库地址。

旧安装记录和 v1 清单会自动补全 ID。GitHub 来源采用小写仓库所有者，本地来源采用 `@local`，插件名保留原 ID（包括已有的 `dm-`）。运行 `dm list` 可查看迁移结果。已有插件的钩子继续使用原数据目录。管理器兼容 v1 至 v3 清单。导出时保留本地执行名，离线包中每个插件的相对路径为 `plugins/@作者名/插件名`。

安装时可加 `--replace` 替换同一 ID 的已有程序。编译或元数据校验失败时原版本仍可使用。安装期间会执行仓库的 Cargo 构建代码和插件的元数据命令，请选择信任的来源。

插件可通过现有的 `--dameng-plugin-info` 接口声明配置项和安装、升级、移除的前后钩子。`dm show <ID>` 显示配置说明、默认值和已声明的钩子。加 `--format json` 可供脚本读取。元数据探测也接受 JSON。插件可以把 `dm-plugin.toml` 编进程序，离线安装仍只需分发二进制。见[插件开发指南](docs/guide.md#声明配置和生命周期钩子)。

## Release、迁移与离线安装

将下面的 `@author/plugin` 换成已发布当前平台兼容程序的插件 ID。

```sh
dm install @author/plugin
dm show @author/plugin
dm export plugins.toml
dm restore plugins.toml
```

Release 安装会选择当前平台的预编译程序并校验 SHA-256。支持 `--tag` 的管理器可用 `dm install sqllog2db --tag v4.0.0` 安装已验证的版本，再用 `dm show sqllog2db` 核对 `release_tag`。省略标签时安装最新 Release。后续 `dm upgrade` 仍会跟踪最新 Release。清单记录每个插件的来源、版本、已安装程序的摘要，以及 Git 提交和构建选项。恢复时按清单中记录的提交或标签安装。

要在没有网络和 Rust 工具链的同平台机器上安装，先运行 `dm export --bundle dm-kit`，复制整个目录，在目标机器运行 `./dm-kit/dm install --offline dm-kit`。从 Mac 为 Linux 准备单个插件可用 `dm download --release OWNER/REPO --target x86_64-unknown-linux-gnu --output plugin-linux`。校验和管理器安装步骤见[离线安装指南](docs/install.md#离线安装)。

在 Mac 上为离线 Linux 服务器准备管理器和多个 Release 插件，可运行：

```sh
dm export --bundle linux-kit --target x86_64-unknown-linux-gnu --plugin @example/log-lines
```

将示例 ID 换成实际发布的插件。把目录复制到服务器，进入目录，运行 `sha256sum -c SHA256SUMS` 和 `./dm install --offline .`。目标机保留 Release 来源，联网后仍可用 `dm update` 检查更新。

## 检查和升级

命令用法参照 [Homebrew 手册](https://docs.brew.sh/Manpage)。

```sh
dm upgrade -n              # 预览哪些插件可升级
dm upgrade                 # 升级全部有更新的插件
dm upgrade log-levels      # 仅升级指定插件
```

需要立即刷新所有来源时，运行 `dm update`。`update`（别名 `up`）将可用版本或 Git 提交号写入插件目录的 DuckDB 数据库。已安装的程序在 `upgrade` 时替换。直接执行 `upgrade` 时，缺少索引或索引已满 24 小时的来源会自动刷新。来源检查最多 8 个并发，等待远端响应期间释放目录锁。固定提交会跳过。管理器自身按[安装指南](docs/install.md)下载并替换新版，或用 Cargo 重新安装。

| 安装来源 | 更新依据 |
| --- | --- |
| GitHub Release | 跟踪仓库的 latest Release，升级下载索引中记录的标签。 |
| GitHub 默认分支 | 比较已安装的提交与远端 HEAD。升级时用原来的包和二进制目标编译指定提交。 |
| GitHub 固定提交 | 保留 `--rev` 固定的版本。要换提交，使用 `install --github OWNER/REPO --rev COMMIT --replace`。 |
| 本地可执行文件 | 读取原安装路径的插件 ID 和版本，按语义化版本比较，包含 `1`、`1.2` 这样的简写。将新版程序放回该路径即可检查和升级。 |

旧 GitHub 安装记录可能缺少提交号，首次升级会重新编译并记录当前提交。如果旧记录未保存多目标仓库的构建选项，可通过 `install --replace` 重新指定。批量升级会逐个处理，单个失败后继续处理其余插件。提交前失败会保留原安装，后置钩子失败时新版已经生效。

### 回退一个插件

`dm rollback @alice/tool` 可在离线环境中恢复上一次 `upgrade`、覆盖安装或替换恢复之前的程序、版本和安装来源。当前本地执行名会保留，下次检查更新时重新读取该来源。管理器只为每个插件保留一次回退机会，重复安装完全相同的来源与程序会保留原有的回退机会。上一版程序缺失、没有执行权限或会占用其他插件的别名时，回退会中止，当前版本和回退记录都会保留。卸载插件会同时清理回退副本。

回退直接切换可执行文件，跳过生命周期钩子。插件配置、数据库和业务数据保持回退时的内容。如果新版曾迁移数据，请先按该插件的说明确认旧版兼容性或恢复备份。导出的清单与离线包仅包含当前版本。

## 配置和日志

与 Neovim 的目录习惯一致，配置、用户数据和运行状态分别使用 XDG 的 config、data、state 根目录。运行 `dm config` 可查看本机的生效路径。下表是没有设置覆盖项时的 macOS 和 Linux 路径。

| 内容 | 位置 |
| --- | --- |
| 管理器配置 | `~/.config/dm-cli/config.toml` |
| 已安装插件的可执行文件 | `~/.local/share/dm-cli/plugins/` |
| 插件数据库与锁文件 | `~/.local/share/dm-cli/data/` |
| 管理器操作日志 | `~/.local/state/dm-cli/dm-cli.log` |

管理器默认安装在 `~/.cargo/bin/dm`。各根目录可通过 `XDG_CONFIG_HOME`、`XDG_DATA_HOME` 和 `XDG_STATE_HOME` 调整。插件可以用 `dm config --path data` 获取有效数据目录，在其下以插件 ID 建子目录。例如，新安装的 `@guangl/log-levels` 可将数据保存在 `data/@guangl/log-levels/`。

配置文件允许单独指定 `plugins_dir`（可执行文件所在目录）、`data_dir`（数据库和锁所在目录）及 `log.file`。相对路径以配置文件所在目录为基准。`[log]` 下的 `level` 默认为 `info`，记录命令结果、耗时（`elapsed_ms`）和插件变更。`warn` 记录警告和错误，`error` 仅记录错误，`off` 关闭文件日志。排查升级慢或失败时，可以只对这次运行启用 `debug`，查看检查了哪些来源、是否下载或编译插件。`trace` 还会记录读取元数据的程序路径。

```sh
dm --log-level debug update
tail -n 30 "$(dm --log-level off config --path log)"
```

```sh
dm config --path config
dm config --path plugins
dm config --path data
dm config --path log
```

**已有安装。** 如果新版默认配置尚未建立、旧 `~/.config/dameng_cli/config.toml` 仍存在，管理器会继续使用旧配置。旧键 `plugin_dir` 指向原存储根，其中 `bin/` 存插件，`plugins.duckdb` 存索引。显式指定 `--home DIR` 或 `DAMENG_CLI_HOME` 可继续使用这种独立布局。迁移已安装插件时，应在管理器停止写入后一起复制数据库、它引用的程序和自定义配置，核对 `list`、`show` 的结果后再处理旧副本。打开旧库时，管理器按当前模式迁移已安装插件；历史内置目录项会被移除。

## 用 DuckDB 查询插件

`dm config` 显示插件数据库的绝对路径。首次列出或管理插件时，程序会创建 `plugins.duckdb`，在同一个事务中迁入已有的 `catalog-v2.toml`。迁移保留旧文件作为备份；之后增删、升级和刷新索引均写入 DuckDB。可执行文件保存在 `dm config --path plugins` 指向的目录。

`plugins` 表每个插件一行，主键是 `id`。可直接用 DuckDB CLI 打开默认位置：

```sh
duckdb -readonly "$(dm config --path data)/plugins.duckdb"
```

```sql
SELECT id, name, version, origin, source FROM plugins ORDER BY origin, id;

SELECT id, revision AS installed_commit, latest AS indexed_commit,
       to_timestamp(checked_at) AS last_checked
FROM plugins
WHERE origin = 'github'
ORDER BY id;
```

`origin` 可取 `github`、`release` 或 `file`。`release_tag` 保存已安装的 Release 标签。`api_version`、`description` 来自插件协议，`executable` 为管理器保存的文件名。`revision`、`package`、`bin` 记录 GitHub 构建选项。`latest` 保存已探测的 Git 提交号、Release 标签或本地版本号，`checked_at` 是 Unix 秒。缺省字段为 SQL NULL。

只读查询可以共存。运行安装、移除或刷新等写入命令前，请先退出外部 DuckDB 会话，释放数据库文件锁。管理器自身用文件锁协调进程，探测插件和编译期间会释放数据库连接。默认发布构建内嵌 DuckDB，引擎随管理器安装；上述交互式 SQL 示例使用单独的 DuckDB CLI。

旧自定义 SQL 定义保存在原 `catalog.toml`，如需继续使用，请将逻辑移入 Rust 程序再安装。

## 源码目录

| 目录 | 职责 |
| --- | --- |
| `src/cli/` | 命令参数、补全和子命令处理。新增子命令时，在 `args.rs` 声明参数，在 `commands/` 接入处理逻辑。 |
| `src/plugins/` | 插件发现、安装、调用、生命周期钩子和升级。 |
| `src/sources/` | 从 Git 仓库构建插件、从 GitHub Release 获取预编译包。扩展远程安装来源时，在这里实现获取逻辑。 |
| `src/catalog/` | 插件元数据、DuckDB 表结构、迁移及查询。建表脚本位于 `schema.sql`。 |
| `src/transfer/` | 插件导出、离线包清单和恢复。 |
| `src/runtime/` | 配置、日志、错误诊断、文件校验及阻塞任务执行。 |

## 测试与覆盖率

运行 `cargo test --locked` 测试默认内嵌 DuckDB 的构建。CI 还会在 macOS 上使用动态库运行全套 Rust 测试，项目行覆盖率低于 95% 时检查失败并阻止发布。使用 rustup 和 Homebrew 时可在本机复现。

```sh
rustup component add llvm-tools-preview
cargo install cargo-llvm-cov --version 0.8.7 --locked
brew install duckdb
export DUCKDB_LIB_DIR="$(brew --prefix duckdb)/lib"
cargo llvm-cov --locked --no-default-features --summary-only --fail-under-lines 95
```

统计范围为当前平台编译的 Rust 代码。Shell 和 PowerShell 安装脚本由各自的平台测试验证。
