---
layout: default
title: GitHub 仓库、验证与发布
---

# GitHub 仓库、验证与发布


本仓库发布管理器 `dm`。插件可独立建仓，以自己的 Rust 包名、版本、业务命令和 GitHub Release 发布。下面以 `OWNER/log-levels` 表示插件仓库；执行命令前请换成实际仓库名。

## 准备仓库

管理器仓库已包含 Cargo 源码、锁文件、集成测试和 Actions 工作流。要创建独立插件仓库，可把 `examples/log-levels/` 下的 `Cargo.toml`、`Cargo.lock`、`src/` 和 `README.md` 放到新仓库根目录。插件 README 应写明业务命令、参数名和类型、必填项和默认值、输入输出、退出码，并给出一组可以复现的输入和预期输出。[插件命令文档示例](https://github.com/guangl/dameng-cli/blob/main/examples/log-levels/README.md)

将本项目的工作流复制到插件仓库的同一路径 `.github/workflows/ci-release.yml`，按插件实际名称调整开头的环境变量。工作区中的包名和二进制名可以不同。[工作流文件](https://github.com/guangl/dameng-cli/blob/main/.github/workflows/ci-release.yml)

```yaml
env:
  PACKAGE: log-levels
  BINARY: log-levels
  PROBE_ARG: --dameng-plugin-info
```

在**插件仓库根目录**完成本地验收。示例假设 Rust 工具链与 `dm` 已经安装。

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release --bin log-levels
target/release/log-levels --dameng-plugin-info

plugin_test_dir=$(mktemp -d)
dm --home "$plugin_test_dir" install target/release/log-levels
dm --home "$plugin_test_dir" show log-levels
dm --home "$plugin_test_dir" upgrade -n log-levels
```

## 首次发布源码与日常改动

如果插件目录尚未纳入 Git 管理，在仓库根目录创建忽略规则并提交源码、锁文件、说明和工作流。

```sh
git init -b main
printf '/target/\n' >> .gitignore
git add .gitignore Cargo.toml Cargo.lock src README.md .github/workflows/ci-release.yml
git commit -m "Add Rust plugin and release workflow"
```

准备公开或共享时，在 GitHub 创建仓库，配置 `origin`，再推送当前提交。如果使用已认证的 GitHub CLI，可在这个**独立插件仓库**内执行下列命令；示例创建私有仓库，公开发布时可选择 `--public`。

```sh
gh repo create OWNER/log-levels --private --source . --remote origin --push
```

随后用主题分支提交改动并发起 PR。推送到 `main` 或创建、更新 PR 后，Actions 会在 Linux x86_64、Linux ARM64 和 macOS Apple Silicon 三个平台运行格式检查、Clippy、测试、发布模式编译及程序入口检查。管理器测试包含本地二进制安装和通过 Git 仓库编译升级的场景。可在 PR 中查看检查结果，再合并通过的改动。[GitHub Actions 触发条件](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/trigger-a-workflow)

```sh
git push -u origin HEAD
gh pr create --base main --fill
gh pr checks --watch
```

源码进入 GitHub 后即可安装。私有仓库需要本机的 Git 和 Cargo 能读取仓库。多包仓库可加 `--package PACKAGE --bin BINARY`。需要复现某次构建时，使用 `--rev` 指定完整提交号。

```sh
dm install --github OWNER/log-levels
dm show @guangl/log-levels
```

## 标签与 Release

发布 dm 管理器时，在同一份 PR 中更新仓库根目录的 [CHANGELOG.md](https://github.com/guangl/dameng-cli/blob/main/CHANGELOG.md) 和安装指南中的下载版本，记录从上个标签以来的用户可见变化及升级注意事项。发布后核对标签提交、Release 说明、三个平台的程序及各自的 SHA-256 摘要。

也可以在 GitHub 上用 squash 合并发布 PR，并把合并提交标题精确设为 `Release v<包版本>`。此时 main 工作流核对包版本，等待三个平台测试和安装验证通过，再为同一提交创建标签和 Release。普通合并仍只运行检查。

1. 在发布 PR 中修改对应包的 `Cargo.toml` 版本并更新、提交 `Cargo.lock`。例如从 `0.1.0` 升到 `0.1.1` 时，可运行 `cargo check` 刷新锁文件，再运行上述带 `--locked` 的检查。插件的 `version` 建议取 `env!("CARGO_PKG_VERSION")`。
2. PR 合并后，在待发布的提交上创建 `v<包版本>` 标签并推送。下例从远端 `main` 取发布提交，适用于该提交的包版本恰为 `0.1.1`。
3. 标签触发同一工作流。三个平台均验证通过、标签与包版本相符后，发布任务创建 GitHub Release，附上三个平台的原生程序。GitHub 为每个附件提供 SHA-256 摘要。含预发布版本标识的标签会创建预发布 Release。PR 检查仅需仓库读取权限，发布任务通过 `GITHUB_TOKEN` 获取 `contents: write`。[GitHub Release 创建参数](https://cli.github.com/manual/gh_release_create)

```sh
git fetch origin main
git tag -a v0.1.1 origin/main -m "Release v0.1.1"
git push origin v0.1.1
gh run list --workflow ci-release.yml
gh release view v0.1.1
```

资产名由二进制名和 Rust 目标组成，例如 `log-levels-aarch64-apple-darwin` 及 `log-levels-x86_64-unknown-linux-gnu`。管理器仓库对应的前缀为 `dm`。根据操作系统和架构选择资产。[GitHub 托管运行器平台](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)

## 使用 Release 中的二进制

以下命令在 Apple Silicon Mac 上下载插件并校验所选文件。GNU/Linux 用户按架构将 `asset` 改为 `log-levels-x86_64-unknown-linux-gnu` 或 `log-levels-aarch64-unknown-linux-gnu`，并选择包含该文件的标签。从仓库根目录以外的任意目录执行即可。

```sh
(
  set -eu
  asset=log-levels-aarch64-apple-darwin
  stage=$(mktemp -d)
  cd "$stage"
  gh release download v0.1.1 --repo OWNER/log-levels -p "$asset" -p SHA256SUMS
  awk -v name="$asset" '$2 == name { print }' SHA256SUMS > selected.sha256
  test -s selected.sha256
  shasum -a 256 -c selected.sha256
  mkdir -p "$HOME/.local/share/dm-plugin-sources"
  install -m 755 "$asset" "$HOME/.local/share/dm-plugin-sources/log-levels"
  dm install "$HOME/.local/share/dm-plugin-sources/log-levels"
)
```

下一版 Release 下载后，把已校验的新文件放回同一来源路径，然后执行 `dm upgrade log-levels`。GitHub 默认分支安装也用同一命令升级。若刚发布的版本尚未进入本机索引，可先运行 `dm update` 强制刷新。显式固定提交的用户用 `install --github OWNER/log-levels --rev COMMIT --replace` 切换版本。

若下载的是管理器自身，可在同样的校验步骤后，将选定资产安装为 PATH 中的 `dm`，例如 `install -m 755 "$asset" "$HOME/.local/bin/dm"`（需先创建该目录并加入 PATH），再运行 `dm --version`。
