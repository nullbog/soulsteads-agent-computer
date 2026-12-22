#!/usr/bin/env bash
# Keep the invocation at EOF: reading a partial piped script must not install.
agent_computer_install() (
    set -euo pipefail
    umask 077

    die() { printf 'agent-computer install: %s\n' "$*" >&2; exit 1; }
    usage() {
        cat <<'USAGE'
Usage: bash install.sh                       # install the pinned public release
       bash install.sh --version vX.Y.Z [--bin-dir ABSOLUTE_PATH]
       bash install.sh --version vX.Y.Z --release-dir ABSOLUTE_PATH [--bin-dir ABSOLUTE_PATH]
       bash install.sh --version vX.Y.Z --github-cli [--bin-dir ABSOLUTE_PATH]

Install a versioned agent-computer release into ~/.local/bin by default.
Use --release-dir for already downloaded assets and SHA256SUMS, or
--github-cli with an already authenticated GitHub CLI for a private release.
This does not install Podman, change permissions, or start a service.
USAGE
    }

    # A bare install uses the reviewed public release; explicit commands keep their tag.
    if [ "$#" -eq 0 ]; then
        set -- --version v0.2.0
    fi
    tag='' bindir='' release_dir='' via_gh=false
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --help|-h) usage; exit 0 ;;
            --github-cli) via_gh=true; shift ;;
            --version|--bin-dir|--release-dir)
                [ "$#" -ge 2 ] && [ -n "$2" ] || die "missing value for $1"
                case "$1" in
                    --version) tag=$2 ;;
                    --bin-dir) bindir=$2 ;;
                    --release-dir) release_dir=$2 ;;
                esac
                shift 2 ;;
            *) die "unknown option: $1" ;;
        esac
    done
    [[ "$tag" =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] ||
        die "supply an exact release tag with --version vX.Y.Z"
    [ -n "$bindir" ] || bindir="${HOME:?HOME is not set}/.local/bin"
    [[ "$bindir" = /* ]] || die "--bin-dir must be an absolute path"
    if [ -n "$release_dir" ]; then
        [[ "$release_dir" = /* ]] || die "--release-dir must be an absolute path"
        [ "$via_gh" = false ] || die "choose either --release-dir or --github-cli"
    fi

    case "$(uname -s):$(uname -m)" in
        Linux:x86_64) target=x86_64-unknown-linux-gnu ;;
        Linux:aarch64|Linux:arm64) target=aarch64-unknown-linux-gnu ;;
        Darwin:arm64) target=aarch64-apple-darwin ;;
        Darwin:x86_64) target=x86_64-apple-darwin ;;
        *) die "no release package for this platform (supported: x86-64 and ARM64 on Linux and macOS)" ;;
    esac
    repo=soulsteads/soulsteads-agent-computer
    asset="agent-computer-${tag}-${target}.tar.gz"
    tmp=$(mktemp -d "${TMPDIR:-/tmp}/agent-computer-install.XXXXXXXX")
    staging=
    cleanup() {
        [ -z "$staging" ] || rm -f -- "$staging"
        rm -rf -- "$tmp"
    }
    trap cleanup EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM

    if [ -z "$release_dir" ]; then
        release_dir=$tmp
        if [ "$via_gh" = true ]; then
            command -v gh >/dev/null 2>&1 || die "--github-cli requires an authenticated GitHub CLI"
            GH_PROMPT_DISABLED=1 gh release download "$tag" --repo "$repo" --dir "$tmp" \
                --pattern "$asset" --pattern SHA256SUMS ||
                die "could not download both assets for $tag using GitHub CLI"
        else
            command -v curl >/dev/null 2>&1 || die "curl is required to download assets"
            base="https://github.com/$repo/releases/download/$tag"
            for name in SHA256SUMS "$asset"; do
                curl --fail --silent --show-error --location --proto '=https' \
                    --proto-redir '=https' --connect-timeout 15 --max-time 180 \
                    --max-filesize 104857600 --output "$tmp/$name" "$base/$name" ||
                    die "could not download $name for $tag; for a private release use --github-cli"
            done
        fi
    fi

    archive="$release_dir/$asset"
    sums="$release_dir/SHA256SUMS"
    [ -f "$archive" ] && [ -f "$sums" ] || die "expected $asset and SHA256SUMS"
    # Snapshot local files before verification so extraction uses the same bytes.
    if [ "$release_dir" != "$tmp" ]; then
        cp -- "$archive" "$tmp/$asset"
        cp -- "$sums" "$tmp/SHA256SUMS"
        archive="$tmp/$asset"
        sums="$tmp/SHA256SUMS"
    fi

    expected=
    while IFS= read -r line || [ -n "$line" ]; do
        if [[ "$line" == *"  $asset" ]]; then
            [[ "$line" =~ ^([0-9a-f]{64})\ \ (.*)$ ]] && [ "${BASH_REMATCH[2]}" = "$asset" ] ||
                die "invalid checksum entry for $asset"
            [ -z "$expected" ] || die "duplicate checksum entries for $asset"
            expected=${BASH_REMATCH[1]}
        fi
    done < "$sums"
    [ -n "$expected" ] || die "no checksum entry for $asset"

    if command -v sha256sum >/dev/null 2>&1; then
        digest=$(sha256sum < "$archive") || die "cannot checksum $asset"
    elif command -v shasum >/dev/null 2>&1; then
        digest=$(shasum -a 256 < "$archive") || die "cannot checksum $asset"
    else
        die "sha256sum or shasum is required"
    fi
    [ "${digest%% *}" = "$expected" ] || die "checksum mismatch for $asset"

    # Stream only the expected member, never extract archive paths onto the host.
    members=$(tar -tzf "$archive") || die "invalid release archive"
    notices=false
    case "$members" in
        $'agent-computer\nLICENSE\nTHIRD-PARTY-NOTICES\nTHIRD-PARTY-NOTICES.sha256')
            notices=true ;;
        agent-computer|$'agent-computer\nLICENSE')
            [ "$tag" = v0.1.0 ] || die "release notices missing" ;;
        *) die "release archive must contain only agent-computer and the release notices" ;;
    esac
    tar -xzOf "$archive" agent-computer > "$tmp/agent-computer" || die "cannot read the release binary"
    [ -s "$tmp/agent-computer" ] || die "release binary is empty"
    chmod 0755 "$tmp/agent-computer"
    installed_version=$("$tmp/agent-computer" --version) ||
        die "release binary did not run on this host"
    [ "$installed_version" = "agent-computer ${tag#v}" ] ||
        die "release binary version does not match $tag"

    mkdir -p -- "$bindir"
    bindir=$(cd -- "$bindir" && pwd -P)
    destination="$bindir/agent-computer"
    [ ! -L "$destination" ] && { [ ! -e "$destination" ] || [ -f "$destination" ]; } ||
        die "refusing to replace a symlink or non-file at $destination"
    if [ "$notices" = true ]; then
        # Keep notices outside PATH and retain the old set when upgrading.
        notice_dir="$bindir/.agent-computer-notices-$expected"
        for file in LICENSE THIRD-PARTY-NOTICES THIRD-PARTY-NOTICES.sha256; do
            tar -xzOf "$archive" "$file" > "$tmp/$file"
            [ -s "$tmp/$file" ] || die "empty notice file"
        done
        if mkdir -m 700 -- "$notice_dir" 2>/dev/null; then
            cp -- "$tmp/LICENSE" "$tmp/THIRD-PARTY-NOTICES" "$tmp/THIRD-PARTY-NOTICES.sha256" "$notice_dir/"
        else
            [ -d "$notice_dir" ] && [ ! -L "$notice_dir" ] || die "invalid notice directory"
            for file in LICENSE THIRD-PARTY-NOTICES THIRD-PARTY-NOTICES.sha256; do
                [ -f "$notice_dir/$file" ] && [ ! -L "$notice_dir/$file" ] &&
                    cmp -s "$tmp/$file" "$notice_dir/$file" || die "release notices conflict"
            done
        fi
    fi
    staging=$(mktemp "$bindir/.agent-computer.XXXXXXXX")
    cp -- "$tmp/agent-computer" "$staging"
    chmod 0755 "$staging"
    mv -f -- "$staging" "$destination"
    staging=
    printf 'Installed %s at %s\n' "$installed_version" "$destination"
    case ":$PATH:" in
        *":$bindir:"*) ;;
        *) printf 'Add %s to your PATH to run agent-computer by name.\n' "$bindir" ;;
    esac
)
if true; then agent_computer_install "$@"; fi
