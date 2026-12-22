# Install Agent Computer

Agent Computer ships a native CLI. A Linux host with rootless Podman or Docker is required to run a workspace. The Mac packages support the portable CLI, including help and version inspection. Installing them does not provision a Linux host, an engine, a VM or a service.

Download the assets for your host and `SHA256SUMS` from the [same release](https://github.com/soulsteads/soulsteads-agent-computer/releases/tag/v0.2.0).

| Host | Native archive | Debian package |
| --- | --- | --- |
| Linux x86-64 | `agent-computer-v0.2.0-x86_64-unknown-linux-gnu.tar.gz` | `agent-computer_0.2.0-1_amd64.deb` |
| Linux ARM64 | `agent-computer-v0.2.0-aarch64-unknown-linux-gnu.tar.gz` | `agent-computer_0.2.0-1_arm64.deb` |
| Intel Mac | `agent-computer-v0.2.0-x86_64-apple-darwin.tar.gz` | |
| Apple Silicon | `agent-computer-v0.2.0-aarch64-apple-darwin.tar.gz` | |

Linux qualification uses Ubuntu 24.04. Check the Debian runtime requirements with `dpkg-deb -f FILE.deb Depends`. The Mac builds run on macOS 15 and have no Apple Developer ID signing or notarization. Your Mac’s security policy may prevent running downloaded binaries.

## Bash

This version-pinned command downloads the installer and selects the native archive for your host. It checks the exact archive checksum from the release and runs the version check before replacing `~/.local/bin/agent-computer`. It stores the matching license and notices under a hidden directory beside the executable.

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-computer/v0.2.0/install.sh -o agent-computer-install.sh && bash agent-computer-install.sh --version v0.2.0
```

From the repository, use a previously downloaded archive and manifest with an absolute path. Choose a separate destination to test before upgrading.

```bash
bash install.sh --version v0.2.0 --release-dir "$PWD/dist" --bin-dir "$PWD/test-bin"
./test-bin/agent-computer --version
./test-bin/agent-computer --help
```

For private GitHub downloads, `--github-cli` uses an already authenticated GitHub CLI instead of `--release-dir`. Keep your previous executable or verified archive to roll back. Back up your workspace data before changing any runtime.

## Debian

After downloading the package and manifest, verify the exact file before installing it. On ARM64, replace `amd64` with `arm64`.

```bash
package=agent-computer_0.2.0-1_amd64.deb
grep -F "  $package" SHA256SUMS | sha256sum -c - && sudo apt install "./$package"
```

## Homebrew

Generate a local formula from all four verified archive entries. The formula downloads the correct public asset for your OS and processor. The shared Soulsteads tap maintains its own release pins.

```bash
bash packaging/render-formula.sh v0.2.0 dist/SHA256SUMS > agent-computer.rb
```

Test a generated formula in a local tap with `brew install` and `brew test` before updating a public tap. See [the lifecycle guide](../docs/workspace-guide.md#create-your-persistent-workspace) for Linux engine setup.

## Maintainer checks

1. Reconcile the locked dependency notices, version, lockfile and changelog. Run `bash tests/install-offline.sh` and `python3 -B tests/release.py`.
2. The pull request validates all four native platforms. After review and merge, dispatch **Native package smoke** from `main` with the full tested commit as `expected_sha`. A main dispatch saves the per-runner Rust dependency cache.
3. Download `agent-computer-verified-<sha>-attempt-<n>` from one successful dispatch. Check `provenance.json` against the main SHA, workflow run, attempt, target set and Cargo.lock digest. Run `shasum -a 256 -c SHA256SUMS`. A retry needs all four platforms from the same attempt.
4. Stage the four archives, two Debian packages, provenance and manifest in the exact tag’s GitHub draft. Compare the staged bytes and verify the tag before publishing. The published-event job reads the existing GitHub release and checks the tag and checksums. It never uploads files or rebuilds the CLI.
