---
layout: default
title: 安装 dm
---

# 安装 dm

## 下载、校验并安装

在 Apple 芯片 Mac 或 x86_64、ARM64 的 GNU/Linux 上运行以下命令。安装脚本会选择当前平台的 GitHub Release 程序，按 GitHub 提供的 SHA-256 摘要校验后，安装到 `~/.cargo/bin/dm`。需要 `curl`、一个 JSON 解析工具（`jq` 或 `python3`）和一个校验工具（`sha256sum` 或 `shasum`）。

```sh
installer=$(curl -fsSL https://guangl.github.io/dameng-cli/install.sh) && sh -c "$installer"
```

安装成功后，将安装目录加入当前终端的 `PATH` 并核对版本。

```sh
export PATH="$HOME/.cargo/bin:$PATH"
dm --version
```

默认获取最新 Release。要在另一台机器安装同一版本，可指定管理器标签。下面的命令把 v0.2.3 安装到自选目录。

```sh
installer=$(curl -fsSL https://guangl.github.io/dameng-cli/install.sh) && sh -c "$installer" install.sh --version v0.2.3 --bin-dir "$HOME/.local/bin"
```

安装成功后，运行 `"$HOME/.local/bin/dm" --version` 核对指定目录中的版本。

在源码目录中，可直接运行 `sh docs/install.sh`，参数与在线安装相同。要在新终端中直接使用 `dm`，将所选目录加入 shell 配置文件的 `PATH`。手工下载时，可以用 `uname -sm` 对照下表选择发行文件。[GitHub Releases](https://github.com/guangl/dameng-cli/releases)

| `uname -sm` | 对应的 Release 文件 |
| --- | --- |
| `Darwin arm64` | `dm-aarch64-apple-darwin` |
| `Linux x86_64`（GNU/Linux） | `dm-x86_64-unknown-linux-gnu` |
| `Linux aarch64`（GNU/Linux） | `dm-aarch64-unknown-linux-gnu` |

## Windows x64 (PowerShell 7)

在 Windows x64 上打开 PowerShell 7（`pwsh`）。如果使用当前仓库源码，先安装 Rust 的 `x86_64-pc-windows-msvc` 工具链、Visual Studio Build Tools 的「使用 C++ 的桌面开发」工作负载和 Windows SDK，然后在仓库根目录运行以下命令。

```powershell
cargo +stable-x86_64-pc-windows-msvc install --path . --locked --bin dm
dm.exe --version
```

使用预编译程序时，选择包含 `dm-x86_64-pc-windows-msvc.exe` 的 GitHub Release。v0.2.3 及更早的 Release 没有此文件。下列命令从最新 Release 下载，按 GitHub 提供的 SHA-256 摘要校验并试运行 `--version` 后，将程序安装到 `$HOME\.cargo\bin\dm.exe`。

```powershell
$installer = Invoke-RestMethod https://guangl.github.io/dameng-cli/install.ps1
& ([scriptblock]::Create($installer))
dm.exe --version
dm.exe list
```

在源码目录中也可以运行 `& .\docs\install.ps1` 下载发行包。用 `-Version <标签>` 固定版本，用 `-BinDir <目录>` 选择安装位置。安装脚本会在当前会话设置 `Path`。要在之后打开的 PowerShell 中使用，请把脚本输出的安装目录加入 Windows 环境变量编辑器中当前用户的 `Path`。

如果 PowerShell 配置给 `dm` 设置了别名，可以直接用 `dm.exe` 调用管理器。用 `dm.exe search` 查看插件。在线安装需要插件的 Release 提供 Windows x64 程序。已有 Windows 插件程序时可从本地路径安装，例如在仓库根目录编译并运行示例插件。

```powershell
cargo build --release --manifest-path examples/log-levels/Cargo.toml
dm.exe install .\examples\log-levels\target\release\log-levels.exe
dm.exe show log-levels
dm.exe log-levels --help
```

## 安装第一个插件

以 SQL 日志解析工具为例，先按用途查找，然后按短名安装并查看插件用法。

```sh
dm search 日志
dm install sqllog2db
dm sqllog2db --help
```

短名安装从 v0.2.3 开始支持。v0.2.2 可使用 `dm install @guangl/sqllog2db`，v0.2.1 可使用 `dm install --release guangl/dm-database-sqllog2db`。

要复现生产环境的插件版本，可先运行 `dm help install` 确认当前管理器支持 `--tag`，然后在新环境执行以下命令。输出中的 `release_tag` 应为 `v4.0.0`。如果已经安装了其他版本，确认要替换后加 `--replace`。

```sh
dm install sqllog2db --tag v4.0.0
dm show sqllog2db
```

`--tag` 只选择本次安装的 Release。后续 `dm upgrade` 仍可升级到最新 Release。

## 从 crates.io 安装

准备 Rust 和 C++ 编译工具链后运行：

```sh
cargo install dameng-cli --locked
dm --version
```

## 从源码构建

准备 Git、Rust 和 C++ 编译工具链。在含有 dm 二进制目标的项目根目录执行以下命令，默认安装到 Cargo 的 bin 目录。

```sh
cargo install --path . --locked --bin dm
```

## 升级管理器

从 v0.2.1 升级前可查阅[更新日志](https://github.com/guangl/dameng-cli/blob/main/CHANGELOG.md)，了解插件 ID 迁移和列表输出的变化。

从 Release 安装时，重新运行安装脚本即可升级。使用自定义目录的用户需再次指定相同目录，PowerShell 用 `-BinDir`，macOS 和 Linux 用 `--bin-dir`。使用 Cargo 的用户可重新运行对应的安装命令。在 PowerShell 中用 `(Get-Command dm.exe -CommandType Application | Select-Object -First 1).Source`、在 macOS 或 Linux 终端用 `command -v dm` 查看路径，再用 `dm --version` 核对版本。已安装插件用 `dm upgrade -n` 预览更新，用 `dm upgrade` 执行升级。[命令参考](commands.md)

## 离线安装

**同平台整套迁移。** 在已装好插件的机器上用内嵌 DuckDB 的管理器生成离线目录。源机和目标机需要匹配 Rust 目标三元组，包括 CPU、操作系统和 Linux libc。离线包包含当前管理器和各插件程序。插件自己的数据库、业务配置和运行时依赖需要单独迁移。

```sh
dm export --bundle dm-kit
```

把整个 `dm-kit` 目录复制到目标机器。在该目录中校验文件，安装管理器并导入插件。默认情况下，目标机器可以从空目录开始，无需安装 Cargo、Git 或 curl。

```sh
cd dm-kit
# macOS
shasum -a 256 -c SHA256SUMS
# Linux 可用 sha256sum -c SHA256SUMS
mkdir -p "$HOME/.cargo/bin"
install -m 755 ./dm "$HOME/.cargo/bin/dm"
"$HOME/.cargo/bin/dm" install --offline .
"$HOME/.cargo/bin/dm" list
```

在 Windows x64 目标机上，可以在 PowerShell 7 中直接使用离线包内的管理器。

```powershell
Set-Location -LiteralPath .\dm-kit
Get-Content -LiteralPath .\SHA256SUMS | ForEach-Object {
    $hash, $file = $_ -split '  ', 2
    if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $hash) {
        throw "SHA-256 校验失败 $file"
    }
}
.\dm.exe install --offline .
.\dm.exe list
```

每个插件在登记前校验摘要、ID 和版本，并复制到管理器目录。重复导入相同记录会跳过。已有同 ID 的其他安装需要显式添加 `--replace`。

恢复时，管理器在同一个事务中登记程序和本地执行名。若在准备期间或运行前置钩子时，清单里的任一插件被其他操作改名、替换或移除，管理器会中止本批写入。先用 `dm list` 确认当前状态，再重试。其他操作和钩子已经写入的外部数据会保留。

原来的 Git 和 Release 来源会保留，恢复联网后即可继续检查更新。本地来源仍指向导出时的原路径，若源文件已迁移可用 `install 新路径 --replace` 更新登记。

**跨平台准备整套 Release 插件。** 在联网机器上选择目标平台和一个或多个插件：

```sh
dm export --bundle linux-kit --target x86_64-unknown-linux-gnu \
  --plugin @example/log-lines
```

将示例 ID 换成实际发布的插件。可重复使用 `--plugin`。已安装的插件使用登记的仓库、标签和本地执行名。尚未安装的插件按 ID 查找最新 Release，生成包时校验下载摘要，目标机安装时再检查插件 ID 并读取程序声明的版本。省略 `--plugin` 会选中全部已安装插件。跨平台导出需要每项都有对应的 Release 资产，本地文件或 Git 源码安装可以用同平台离线包迁移。

目录内含目标平台的管理器、插件、清单和 SHA256SUMS。跨平台时管理器默认从 dameng-cli 的最新 Release 获取，若使用开发构建，可加 `--manager /path/to/target/dm` 指定自己准备的目标平台程序。包含本地执行名或待探测版本的 v3 包需要 dm 0.2.2 或更高版本。把目录复制到目标机后，在目录内运行：

```sh
sha256sum -c SHA256SUMS
./dm install --offline .
./dm list
```

普通清单和离线包都保留 `rename` 或 `install --as` 设置的执行名。清单指定的名称与目标机已有设置不同时，使用 `--replace` 才会覆盖。旧清单和未指定本地执行名的记录会保留目标机的已有命名。若目标机的其他插件占用了清单指定的执行名，恢复会在安装前列出冲突 ID。用 `dm rename` 调整命名后可重新运行原命令。恢复会在同一笔目录事务中更新程序和执行名。两个或多个插件可以直接交换执行名，即使同时升级程序也无需临时改名。

**跨平台准备单个插件。** 在联网的 Mac 上为 Linux x86_64 主机下载插件时，将 `OWNER/REPO` 换成已发布对应平台插件的仓库。目标主机需另备与其平台匹配的 dm 管理器。将输出文件带到目标主机后运行第二条命令。

```sh
dm download --release OWNER/REPO --target x86_64-unknown-linux-gnu --output plugin-linux
dm install ./plugin-linux
```

`download` 默认获取最新 Release。加 `--tag TAG` 可下载指定标签的程序。安装到目标机器前，`download` 只校验并提取插件程序。单文件安装登记为本地来源。Release 资产名应以 `-<target>`、`-<target>.exe`、`-<target>.tar.gz` 或 `-<target>.zip` 结尾，每个平台需能唯一匹配。压缩包支持 `<程序>[-<标签>]-<target>` 的命名，在根目录或同名顶层目录中放置程序。读取 ZIP 时，Windows 下载机使用系统自带的 `tar.exe`，macOS 和 Linux 下载机使用 `unzip`。支持 GitHub 资产的 SHA-256 digest 和发布者的 `SHA256SUMS`；两者都有时均须匹配。

**仅迁移清单。** `dm export plugins.toml` 写出全部插件的来源和已安装版本。目标机器用 `dm restore plugins.toml` 重新获取。源码来源按记录的提交编译，Release 来源按原标签下载目标平台的程序，本地来源读取原路径。原路径无法访问时，把对应二进制放在 `files/@作者名/插件名`，使用 `dm restore plugins.toml --files-dir ./files`。每次导出需指定新的文件或目录。
