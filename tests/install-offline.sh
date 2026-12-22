#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname "$0")/.."
root=$(mktemp -d "${TMPDIR:-/tmp}/agent-computer-install-test.XXXXXXXX")
trap 'rm -rf -- "$root"' EXIT
export HOME="$root/home"
mkdir -p "$HOME" "$root/payload" "$root/release"
tag=v0.1.0
make_release() {
    local version=$1
    cat > "$root/payload/agent-computer" <<BIN
#!/bin/sh
[ "\$1" = --version ] || exit 2
printf '%s\\n' 'agent-computer $version'
BIN
    local prefix="agent-computer-$tag" asset target
    for target in x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu aarch64-apple-darwin x86_64-apple-darwin; do
        asset="$prefix-$target.tar.gz"
        tar -czf "$root/release/$asset" -C "$root/payload" agent-computer
    done
    make_sums
}
hash() {
    if command -v sha256sum >/dev/null 2>&1; then sha256sum < "$1"; else shasum -a 256 < "$1"; fi
}
make_sums() {
    : > "$root/release/SHA256SUMS"
    for asset in "$root/release/"*.tar.gz; do
        digest=$(hash "$asset")
        printf '%s  %s\n' "${digest%% *}" "${asset##*/}" >> "$root/release/SHA256SUMS"
    done
}
assert_refuses() {
    expected=$1
    shift
    if bash ./install.sh --version "$tag" --release-dir "$root/release" "$@" >"$root/err" 2>&1; then
        printf 'installer should have rejected: %s\n' "$expected" >&2
        exit 1
    fi
    grep -F "$expected" "$root/err"
    [ "$("$HOME/.local/bin/agent-computer" --version)" = "agent-computer 0.1.0" ]
}
make_release 0.1.0
bash -n ./install.sh
bash -n packaging/render-formula.sh
bash ./install.sh --version "$tag" --release-dir "$root/release"
[ "$("$HOME/.local/bin/agent-computer" --version)" = "agent-computer 0.1.0" ]
bash ./install.sh --version "$tag" --release-dir "$root/release"
bash packaging/render-formula.sh "$tag" "$root/release/SHA256SUMS" > "$root/agent-computer.rb"
while IFS=' ' read -r sha name; do
    grep -F "$name" "$root/agent-computer.rb"
    grep -F "$sha" "$root/agent-computer.rb"
done < "$root/release/SHA256SUMS"
if command -v ruby >/dev/null 2>&1; then ruby -c "$root/agent-computer.rb"; fi

case "$(uname -s):$(uname -m)" in
    Linux:x86_64) target=x86_64-unknown-linux-gnu ;;
    Linux:aarch64|Linux:arm64) target=aarch64-unknown-linux-gnu ;;
    Darwin:arm64) target=aarch64-apple-darwin ;;
    Darwin:x86_64) target=x86_64-apple-darwin ;;
    *) printf 'unsupported test host\n' >&2; exit 1 ;;
esac
asset="$root/release/agent-computer-$tag-$target.tar.gz"
printf 'corrupted\n' >> "$asset"
assert_refuses 'checksum mismatch'
make_release 0.1.0
cat "$root/release/SHA256SUMS" > "$root/duplicate"
cat "$root/duplicate" >> "$root/release/SHA256SUMS"
assert_refuses 'duplicate checksum'
if bash packaging/render-formula.sh "$tag" "$root/release/SHA256SUMS" > "$root/invalid-formula"; then exit 1; fi
[ ! -s "$root/invalid-formula" ]
make_release 0.2.0
assert_refuses 'version does not match'
make_release 0.1.0
printf 'not an asset\n' > "$root/payload/extra"
tar -czf "$asset" -C "$root/payload" agent-computer extra
make_sums
assert_refuses 'must contain only agent-computer'
make_release 0.1.0
mkdir -p "$root/links" "$root/victim"
ln -s "$root/victim" "$root/links/agent-computer"
assert_refuses 'refusing to replace a symlink' --bin-dir "$root/links"
[ -L "$root/links/agent-computer" ] && [ ! -e "$root/victim/agent-computer" ]

# Native packaging fixture (the binary is a deterministic shell test double).
chmod 0755 "$root/payload/agent-computer"
printf 'fixture license\n' > "$root/payload/LICENSE"
bash packaging/package-release.sh "$tag" "$root/payload/agent-computer" "$root/payload/LICENSE" "$root/packaged"
published="$root/packaged/agent-computer-$tag-$target.tar.gz"
cp -- "$published.sha256" "$root/packaged/SHA256SUMS"
[ "$(tar -xzOf "$published" LICENSE)" = "fixture license" ]
bash ./install.sh --version "$tag" --release-dir "$root/packaged" --bin-dir "$root/packaged-install"
cmp -- "$root/payload/agent-computer" "$root/packaged-install/agent-computer"
cmp THIRD-PARTY-NOTICES "$root/packaged-install"/.agent-computer-notices-*/THIRD-PARTY-NOTICES
bash ./install.sh --version "$tag" --release-dir "$root/packaged" --bin-dir "$root/packaged-install"
printf 'corrupt' > "$root/packaged-install"/.agent-computer-notices-*/THIRD-PARTY-NOTICES
if bash ./install.sh --version "$tag" --release-dir "$root/packaged" --bin-dir "$root/packaged-install"; then exit 1; fi
cmp -- "$root/payload/agent-computer" "$root/packaged-install/agent-computer"
if bash packaging/package-release.sh "$tag" "$root/payload/agent-computer" "$root/payload/LICENSE" "$root/packaged"; then exit 1; fi

# Treat a cut in the final invocation like any incomplete top-level command.
{ sed '$d' ./install.sh; printf '%s' 'if true; then agent_computer_install'; } |
    HOME="$root/partial-home" bash 2>"$root/partial-error" && exit 1
[ ! -e "$root/partial-home" ]

# Test the bare streamed command via the real installer, with a local release
# fixture standing in for GitHub transport across all CI architectures.
tag=v0.2.0
make_release 0.2.0
chmod 0755 "$root/payload/agent-computer"
bash packaging/package-release.sh "$tag" "$root/payload/agent-computer" "$root/payload/LICENSE" "$root/pinned"
asset="agent-computer-$tag-$target.tar.gz"
cp -- "$root/pinned/$asset.sha256" "$root/pinned/SHA256SUMS"
mkdir "$root/mockbin" "$root/piped-home"
cat > "$root/mockbin/curl" <<'CURL'
#!/usr/bin/env bash
set -euo pipefail
url=${!#}
base=https://github.com/soulsteads/soulsteads-agent-computer/releases/download/v0.2.0/
[[ "$url" = "$base"* && "${url#"$base"}" != */* ]]
while [ "$#" -gt 1 ]; do
    if [ "$1" = --output ]; then
        cp -- "$PINNED_FIXTURE/${url#"$base"}" "$2"
        exit 0
    fi
    shift
done
exit 2
CURL
chmod 0755 "$root/mockbin/curl"
cat ./install.sh | HOME="$root/piped-home" PATH="$root/mockbin:$PATH" PINNED_FIXTURE="$root/pinned" bash
[ "$("$root/piped-home/.local/bin/agent-computer" --version)" = "agent-computer 0.2.0" ]

# A complete top-level function definition without its EOF invocation is inert.
sed '$d' ./install.sh | HOME="$root/partial-home" bash -s -- --version "$tag" --release-dir "$root/release"
[ ! -e "$root/partial-home" ]
printf 'Offline installer and formula fixtures passed.\n'
