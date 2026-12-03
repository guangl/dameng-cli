#!/bin/sh
# Install the dm manager from a verified GitHub Release.
set -eu

die() {
    printf '%s\n' "$*" >&2
    exit 1
}

usage() {
    printf '%s\n' '用法：sh install.sh [--version <Release 标签>] [--bin-dir <安装目录>]' \
        '默认安装最新 Release 到 $HOME/.cargo/bin/dm。'
}

fetch() {
    curl -q --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
        --connect-timeout 15 --max-time 300 --retry 2 --header "Accept: $1" --output "$2" --url "$3"
}

# Return the numeric asset ID and digest. Older releases named the binary dm-cli.
select_asset() {
    if command -v jq >/dev/null 2>&1; then
        jq -er --arg name "dm-$target" --arg old "dm-cli-$target" --arg tag "$tag" '
            select($tag == "" or .tag_name == $tag)
            | (.assets | INDEX(.name)) | (.[$name] // .[$old])
            | select(.id and .digest) | [.id, .digest] | @tsv
        ' "$stage/release.json"
    else
        python3 - "$stage/release.json" "$target" "$tag" <<'PY'
import json
import sys

path, target, tag = sys.argv[1:]
with open(path, encoding="utf-8") as source:
    release = json.load(source)
if not tag or release["tag_name"] == tag:
    assets = {asset["name"]: asset for asset in release["assets"]}
    asset = assets.get("dm-" + target) or assets.get("dm-cli-" + target)
    if asset and asset.get("digest"):
        print(asset["id"], asset["digest"], sep="\t")
        sys.exit(0)
sys.exit(1)
PY
    fi
}

main() {
    tag=
    bin_dir=
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --version)
                [ "$#" -ge 2 ] || die '--version 需要 Release 标签，例如 v0.2.3'
                tag=$2
                case "$tag" in ''|.|..|-*|*[!a-zA-Z0-9._+-]*) die "无效的 Release 标签：$tag" ;; esac
                shift 2 ;;
            --bin-dir)
                [ "$#" -ge 2 ] && [ -n "$2" ] || die '--bin-dir 需要安装目录'
                case "$2" in --*) die '--bin-dir 需要安装目录' ;; esac
                bin_dir=$2
                shift 2 ;;
            -h|--help) usage; return ;;
            *) usage >&2; die "未知参数：$1" ;;
        esac
    done
    if [ -z "$bin_dir" ]; then
        [ -n "${HOME:-}" ] || die '请设置 HOME 或通过 --bin-dir 指定安装目录。'
        bin_dir=$HOME/.cargo/bin
    fi

    platform="$(uname -s) $(uname -m)"
    if [ "$platform" = 'Darwin x86_64' ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null)" = 1 ]; then
        platform='Darwin arm64'
    fi
    case "$platform" in
        'Darwin arm64') target=aarch64-apple-darwin ;;
        'Linux x86_64') target=x86_64-unknown-linux-gnu ;;
        'Linux aarch64') target=aarch64-unknown-linux-gnu ;;
        *) die "没有适用于 $platform 的 dm 发行文件。可用 cargo install dameng-cli --locked 从源码安装。" ;;
    esac
    command -v curl >/dev/null 2>&1 || die '下载需要 curl。'
    command -v jq >/dev/null 2>&1 || command -v python3 >/dev/null 2>&1 || die '读取 GitHub Release 信息需要 jq 或 python3。'
    if command -v sha256sum >/dev/null 2>&1; then
        hash_tool=sha256sum
    elif command -v shasum >/dev/null 2>&1; then
        hash_tool=shasum
    else
        die '校验下载需要 sha256sum 或 shasum。'
    fi

    case "$bin_dir" in /*) ;; *) bin_dir="$PWD/$bin_dir" ;; esac
    mkdir -p "$bin_dir"
    [ ! -d "$bin_dir/dm" ] || die "目标是目录：$bin_dir/dm"
    stage=$(mktemp -d "$bin_dir/.dm-install.XXXXXXXX")
    trap 'rm -rf "$stage"' 0
    trap 'exit 1' HUP INT TERM

    api=https://api.github.com/repos/guangl/dameng-cli/releases
    endpoint=latest
    if [ -n "$tag" ]; then endpoint=tags/$tag; fi
    fetch application/vnd.github+json "$stage/release.json" "$api/$endpoint" || die "无法获取 dm Release：$endpoint"
    entry=$(select_asset) || die "${tag:-最新 Release} 缺少 $target 的发行文件或 SHA-256 摘要。"
    read -r asset_id digest <<EOF
$entry
EOF
    case "$asset_id" in ''|*[!0-9]*) die 'GitHub Release 资源 ID 无效。' ;; esac
    hash=${digest#sha256:}
    [ "$digest" != "$hash" ] && [ "${#hash}" -eq 64 ] || die 'GitHub Release 的 SHA-256 摘要无效。'
    case "$hash" in *[!0-9a-f]*) die 'GitHub Release 的 SHA-256 摘要无效。' ;; esac

    fetch application/octet-stream "$stage/dm" "$api/assets/$asset_id" || die "下载 $target 的 dm 失败。"
    if [ "$hash_tool" = sha256sum ]; then
        actual=$(sha256sum < "$stage/dm")
    else
        actual=$(shasum -a 256 < "$stage/dm")
    fi
    [ "${actual%% *}" = "$hash" ] || die '下载的 dm 未通过 SHA-256 校验。'
    chmod 755 "$stage/dm"
    version=$("$stage/dm" --version) || die "此发行文件无法在 $platform 运行。Linux 发行文件需要 glibc。"
    mv -f "$stage/dm" "$bin_dir/dm"
    printf '已安装 %s 到 %s/dm\n' "$version" "$bin_dir"
    if [ "$(command -v dm || :)" != "$bin_dir/dm" ]; then
        escaped_dir=$(printf '%s' "$bin_dir" | sed "s/'/'\\\\''/g")
        printf "请先运行 export PATH='%s':\"\$PATH\"\n" "$escaped_dir"
    fi
    printf '%s\n' '运行 dm --help 查看可用命令。'
}

# Keep the invocation last so a truncated download cannot start installing.
main "$@"
