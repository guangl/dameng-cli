---
layout: default
title: 安装 dm
---

# 安装 dm

GitHub Release 提供内嵌 DuckDB 的管理器。先运行 `uname -sm` 确认系统和架构，然后在同一个终端中完成下载、校验和安装。

## 选择发行文件

| `uname -sm` | 对应的 Release 文件 |
| --- | --- |
| `Darwin arm64` | `dm-aarch64-apple-darwin` |
| `Linux x86_64`（GNU/Linux） | `dm-x86_64-unknown-linux-gnu` |
| `Linux aarch64`（GNU/Linux） | `dm-aarch64-unknown-linux-gnu` |

在[最新 Release](https://github.com/guangl/dameng-cli/releases/latest) 中可查看版本说明、各平台的程序及其 SHA-256 摘要。v0.2.0 起管理器程序名为 `dm`。用 `command -v dm` 确认路径，运行 `dm --version` 核对版本。

## 下载、校验并安装

下方脚本需要 `curl` 和 `jq`。它从 GitHub API 获取最新 Release 中当前平台的下载地址和 SHA-256 摘要，校验通过后安装到用户目录。

```sh
(
  set -eu
  case "$(uname -sm)" in
    "Darwin arm64") asset=dm-aarch64-apple-darwin ;;
    "Linux aarch64") asset=dm-aarch64-unknown-linux-gnu ;;
    "Linux x86_64") asset=dm-x86_64-unknown-linux-gnu ;;
    *) echo "请从源码构建此平台的 dm" >&2; exit 1 ;;
  esac
  stage=$(mktemp -d)
  trap 'rm -rf "$stage"' EXIT
  cd "$stage"
  curl -fsSL https://api.github.com/repos/guangl/dameng-cli/releases/latest -o release.json
  entry=$(jq -ec --arg name "$asset" --arg legacy "dm-cli-${asset#dm-}" '
    (.assets | INDEX(.name)) | .[$name] // .[$legacy]
  ' release.json)
  url=$(printf '%s' "$entry" | jq -er '.browser_download_url')
  hash=$(printf '%s' "$entry" | jq -er '.digest | capture("^sha256:(?<hash>[0-9a-f]{64})$").hash')
  printf '%s  %s\n' "$hash" "$asset" > selected.sha256
  curl -fLsS "$url" -o "$asset"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum -c selected.sha256
  else
    shasum -a 256 -c selected.sha256
  fi
  mkdir -p "$HOME/.cargo/bin"
  install -m 755 "$asset" "$HOME/.cargo/bin/dm"
)
```

将安装目录加入当前终端的 PATH。若要长期生效，将第一行写入 shell 配置文件。

```sh
export PATH="$HOME/.cargo/bin:$PATH"
dm --version
dm list
```

### 安装第一个插件

v0.2.1 用户可以运行 `dm install --release guangl/dm-database-sqllog2db`。v0.2.2 支持用完整 ID 安装日志工具：

```sh
dm install @guangl/sqllog2db
dm sqllog2db --help
```

从 `main` 构建的版本还支持短名：`dm install sqllog2db`。第一次输入 `dm` 会列出插件用途和安装命令。运行 `dm search 日志` 可以离线查找插件，安装后再次搜索会显示本机的帮助命令。如果给插件取名为 `logs`，就会看到 `dm logs --help`。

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

从 Release 安装时，再次执行下载脚本即可获取最新版本。要选择特定版本，将脚本中的 `base` 改为 `https://github.com/guangl/dameng-cli/releases/download/<标签>`。通过 Cargo 安装时，在新版源码目录重新运行安装命令。可用 `dm --version` 核对结果。已安装插件用 `dm upgrade` 升级，或用 `dm upgrade -n` 先预览，详见[命令参考](commands.md)。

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

每个插件在登记前校验摘要、ID 和版本，并复制到管理器目录。重复导入相同记录会跳过。已有同 ID 的其他安装需要显式添加 `--replace`。原来的 Git 和 Release 来源会保留，恢复联网后即可继续检查更新。本地来源仍指向导出时的原路径，若源文件已迁移可用 `install 新路径 --replace` 更新登记。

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

`download` 校验发行文件并取出插件程序，不在下载机执行。单文件安装登记为本地来源。Release 资产名应以 `-<target>`、`-<target>.exe`、`-<target>.tar.gz` 或 `-<target>.zip` 结尾，每个平台需能唯一匹配。压缩包支持 `<程序>[-<标签>]-<target>` 的命名，在根目录或同名顶层目录中放置程序。读取 ZIP 需要下载机提供 `unzip`。支持 GitHub 资产的 SHA-256 digest 和发布者的 `SHA256SUMS`；两者都有时均须匹配。

**仅迁移清单。** `dm export plugins.toml` 写出全部插件的来源和已安装版本。目标机器用 `dm restore plugins.toml` 重新获取。源码来源按记录的提交编译，Release 来源按原标签下载目标平台的程序，本地来源读取原路径。原路径无法访问时，把对应二进制放在 `files/@作者名/插件名`，使用 `dm restore plugins.toml --files-dir ./files`。每次导出需指定新的文件或目录。
