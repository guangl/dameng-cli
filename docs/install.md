---
layout: default
title: 安装 dm-cli
---

# 安装 dm-cli

GitHub Release 提供内嵌 DuckDB 的管理器。先运行 `uname -sm` 确认系统和架构，然后在同一个终端中完成下载、校验和安装。

## 选择发行文件

| `uname -sm` | 对应的 Release 文件 |
| --- | --- |
| `Darwin arm64` | `dm-cli-aarch64-apple-darwin` |
| `Linux x86_64`（GNU/Linux） | `dm-cli-x86_64-unknown-linux-gnu` |
| `Linux aarch64`（GNU/Linux） | `dm-cli-aarch64-unknown-linux-gnu` |

在[最新 Release](https://github.com/guangl/dm-cli/releases/latest) 中可查看版本说明、实际发布的文件和 `SHA256SUMS`。安装 v0.1.1 时，Linux ARM64 用户请使用下方的源码构建命令。

## 下载、校验并安装

在下方脚本中填写包含所需文件的 Release 标签。脚本为当前平台选择文件，通过 SHA-256 校验后将其安装到用户目录。

```sh
(
  set -eu
  version=v0.1.1
  case "$(uname -sm)" in
    "Darwin arm64") asset=dm-cli-aarch64-apple-darwin ;;
    "Linux aarch64") asset=dm-cli-aarch64-unknown-linux-gnu ;;
    "Linux x86_64") asset=dm-cli-x86_64-unknown-linux-gnu ;;
    *) echo "请从源码构建此平台的 dm-cli" >&2; exit 1 ;;
  esac
  base="https://github.com/guangl/dm-cli/releases/download/$version"
  stage=$(mktemp -d)
  trap 'rm -rf "$stage"' EXIT
  cd "$stage"
  curl -fLsSO "$base/SHA256SUMS"
  awk -v asset="$asset" '$2 == asset { print }' SHA256SUMS > selected.sha256
  if [ ! -s selected.sha256 ]; then
    echo "$version 未提供 ${asset}，请选用其他版本或从源码构建" >&2
    exit 1
  fi
  curl -fLsSO "$base/$asset"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum -c selected.sha256
  else
    shasum -a 256 -c selected.sha256
  fi
  mkdir -p "$HOME/.local/bin"
  install -m 755 "$asset" "$HOME/.local/bin/dm-cli"
)
```

将安装目录加入当前终端的 PATH。若要长期生效，将第一行写入 shell 配置文件。

```sh
export PATH="$HOME/.local/bin:$PATH"
dm-cli --version
dm-cli list
```

全新安装只显示列表表头。使用 `dm-cli config` 可以查看配置、日志和 DuckDB 文件的位置。

## 从源码构建

准备 Git、Rust 和 C++ 编译工具链。下面的命令按指定标签编译管理器，默认安装到 Cargo 的 bin 目录。

```sh
cargo install --git https://github.com/guangl/dm-cli --tag v0.1.1 --locked --bin dm-cli dm-cli
```

## 升级管理器

从 Release 安装时，将下载脚本中的版本改为新标签并再次执行。通过 Cargo 安装时，用新标签重新运行安装命令。可用 `dm-cli --version` 核对结果。已安装插件的升级使用 `dm-cli update` 和 `dm-cli upgrade`，详见[命令参考](commands.md)。
