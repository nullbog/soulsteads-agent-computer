#!/usr/bin/env bash
# Archive a tested native binary, not a source checkout.
set -euo pipefail
usage() { printf 'Usage: %s vX.Y.Z BINARY LICENSE OUTPUT_DIR\n' "${0##*/}" >&2; exit 2; }
fail() { printf 'package-release: %s\n' "$*" >&2; exit 1; }
[ "$#" -eq 4 ] || usage
tag=$1 binary=$2 license=$3 out=$4
[[ "$tag" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] || usage
case "$(uname -s):$(uname -m)" in
    Linux:x86_64) target=x86_64-unknown-linux-gnu ;;
    Linux:aarch64|Linux:arm64) target=aarch64-unknown-linux-gnu ;;
    Darwin:arm64) target=aarch64-apple-darwin ;;
    Darwin:x86_64) target=x86_64-apple-darwin ;;
    *) fail "no release target for this host" ;;
esac
[ -f "$binary" ] && [ -x "$binary" ] && [ -s "$license" ] ||
    fail "provide a native executable and a non-empty license"
[[ "$binary" = /* ]] || binary="$PWD/$binary"
[ "$("$binary" --version)" = "agent-computer ${tag#v}" ] ||
    fail "native binary version does not match $tag"
mkdir -p -- "$out"
out=$(cd -- "$out" && pwd -P)
tmp=$(mktemp -d "$out/.archive.XXXXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
asset="agent-computer-$tag-$target.tar.gz"
for path in "$out/$asset" "$out/$asset.sha256"; do
    [ ! -e "$path" ] && [ ! -L "$path" ] || fail "will not replace existing $path"
done
cp -- "$binary" "$tmp/agent-computer"
cp -- "$license" "$tmp/LICENSE"
chmod 0755 "$tmp/agent-computer"
chmod 0644 "$tmp/LICENSE"
# Resolve notices relative to this script even when a caller stages the license elsewhere.
project=$(cd -- "$(dirname -- "$0")/.." && pwd -P)
for file in THIRD-PARTY-NOTICES THIRD-PARTY-NOTICES.sha256; do
    [ -s "$project/$file" ] || fail "missing $file"
    cp -- "$project/$file" "$tmp/$file"
    chmod 0644 "$tmp/$file"
done
(cd "$tmp" && shasum -a 256 -c THIRD-PARTY-NOTICES.sha256 >/dev/null)
COPYFILE_DISABLE=1 tar -czf "$tmp/$asset" -C "$tmp" agent-computer LICENSE THIRD-PARTY-NOTICES THIRD-PARTY-NOTICES.sha256
if command -v sha256sum >/dev/null 2>&1; then sum=$(sha256sum < "$tmp/$asset"); else sum=$(shasum -a 256 < "$tmp/$asset"); fi
printf '%s  %s\n' "${sum%% *}" "$asset" > "$tmp/$asset.sha256"
# Use exclusive hard-link creation on the same filesystem to refuse collisions.
ln -- "$tmp/$asset" "$out/"
if ! ln -- "$tmp/$asset.sha256" "$out/"; then
    # Leave the immutable archive available for inspection instead of guessing
    # which checksum should accompany an existing colliding file.
    fail "archive written; checksum destination already exists or is unavailable"
fi
printf '%s\n' "$out/$asset"
