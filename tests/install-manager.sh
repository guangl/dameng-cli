#!/bin/sh
# Run from the repository root with: sh tests/install-manager.sh
set -eu

installer=$(cd "$(dirname "$0")/../docs" && pwd)/install.sh
fixture=$(mktemp -d)
trap 'rm -rf "$fixture"' 0
mkdir -p "$fixture/bin" "$fixture/home with spaces"

cat > "$fixture/bin/uname" <<'SH'
#!/bin/sh
case "$1" in
    -s) echo "$TEST_OS" ;;
    -m) echo "$TEST_ARCH" ;;
    *) exit 1 ;;
esac
SH
cat > "$fixture/bin/sysctl" <<'SH'
#!/bin/sh
[ "$*" = '-n sysctl.proc_translated' ] || exit 1
echo "${TEST_TRANSLATED:-0}"
SH
cat > "$fixture/bin/curl" <<'PY'
#!/usr/bin/env python3
import hashlib
import json
import os
import sys
from pathlib import Path

root = "https://api.github.com/repos/guangl/dameng-cli/releases"
downloads = "https://github.com/guangl/dameng-cli/releases/download/v1.2.3"
args = iter(sys.argv[1:])
url = None
output = None
for arg in args:
    if arg in ("-o", "--output"):
        output = next(args)
    elif arg.startswith("https://"):
        url = arg

assets = []
routes = {}
targets = ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "aarch64-apple-darwin")
for asset_id, target in enumerate(targets, start=1):
    name = f"dm-{target}"
    binary = f'#!/bin/sh\n# {target}\n[ "$1" = "--version" ] || exit 2\necho "dm 1.2.3"\n'.encode()
    if os.environ.get("TEST_PROBE_MARKER"):
        binary = b'#!/bin/sh\n[ "$1" = "--version" ] || exit 2\n: > "$TEST_PROBE_MARKER"\nexit 42\n'
    asset_url = f"{root}/assets/{asset_id}"
    download_url = f"{downloads}/{name}"
    assets.append(dict(name=name, id=asset_id, url=asset_url, browser_download_url=download_url,
                       digest="sha256:" + hashlib.sha256(binary).hexdigest()))
    if os.environ.get("TEST_CORRUPT") == "yes":
        binary += b"# damaged in transit\n"
    routes[asset_url] = routes[download_url] = binary

routes[f"{root}/{os.environ['TEST_ENDPOINT']}"] = json.dumps(
    dict(tag_name="v1.2.3", assets=assets)).encode()
if url not in routes:
    sys.exit(f"unexpected curl URL: {url!r}")
if output and output != "-":
    Path(output).write_bytes(routes[url])
else:
    sys.stdout.buffer.write(routes[url])
PY
chmod +x "$fixture/bin/"*

test_path="$fixture/bin:$PATH"
install_dm() {
    env HOME="$fixture/home with spaces" PATH="$test_path" sh "$installer" "$@"
}

expect_installed() {
    [ "$("$1" --version)" = "dm 1.2.3" ]
    grep -Fqx "# $2" "$1"
}

export TEST_OS=Darwin TEST_ARCH=arm64 TEST_ENDPOINT=latest
install_dm
expect_installed "$fixture/home with spaces/.cargo/bin/dm" aarch64-apple-darwin

export TEST_ARCH=x86_64 TEST_TRANSLATED=1
install_dm --bin-dir "$fixture/rosetta"
expect_installed "$fixture/rosetta/dm" aarch64-apple-darwin
unset TEST_TRANSLATED

export TEST_OS=Linux TEST_ARCH=x86_64 TEST_ENDPOINT=tags/v1.2.3
custom_bin="$fixture/custom bin"
install_dm --bin-dir "$custom_bin" --version v1.2.3
expect_installed "$custom_bin/dm" x86_64-unknown-linux-gnu

export TEST_ARCH=aarch64 TEST_ENDPOINT=latest
# Exercise Python metadata selection even on test hosts with jq installed.
mkdir "$fixture/without-jq"
hash_tool=$(command -v sha256sum || command -v shasum)
for tool in sh python3 mkdir mktemp chmod mv rm sed "$hash_tool"; do
    ln -s "$(command -v "$tool")" "$fixture/without-jq/"
done
(
    test_path="$fixture/bin:$fixture/without-jq"
    install_dm --bin-dir "$custom_bin"
)
expect_installed "$custom_bin/dm" aarch64-unknown-linux-gnu
cp "$custom_bin/dm" "$fixture/previous"

export TEST_CORRUPT=yes
if install_dm --bin-dir "$custom_bin"; then
    echo 'installed a download with an invalid checksum' >&2
    exit 1
fi
cmp "$fixture/previous" "$custom_bin/dm"
expect_installed "$custom_bin/dm" aarch64-unknown-linux-gnu

unset TEST_CORRUPT
export TEST_PROBE_MARKER="$fixture/probe-called"
if install_dm --bin-dir "$custom_bin"; then
    echo 'installed a binary whose version probe failed' >&2
    exit 1
fi
[ -f "$TEST_PROBE_MARKER" ]
cmp "$fixture/previous" "$custom_bin/dm"
expect_installed "$custom_bin/dm" aarch64-unknown-linux-gnu

unset TEST_PROBE_MARKER
export TEST_ARCH=riscv64
if install_dm --bin-dir "$fixture/unsupported"; then
    echo 'accepted an unsupported architecture' >&2
    exit 1
fi
[ ! -e "$fixture/unsupported/dm" ]
echo 'Manager installer tests passed.'
