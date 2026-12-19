# Packaging Agent Computer

The release contract has two independent build targets: native Linux x86-64 and
native Apple Silicon macOS. A Mac package does not prove Podman workspace support.
Build and test the Rust CLI on each target before packaging. The binary must
print `agent-computer X.Y.Z` for `--version`.

On each supported native runner, from the repository root:

```bash
cargo build --locked --release
bash packaging/package-release.sh vX.Y.Z target/release/agent-computer LICENSE dist
```

Collect both resulting tarballs and concatenate their manifest lines into
`SHA256SUMS`. Verify each filename and that each archive passes a native install
test before attaching the tarballs and manifest to the matching GitHub release.
No helper publishes a release or taps a Homebrew repository.

The Linux and Mac artifacts have the following names:

- `agent-computer-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz`
- `agent-computer-vX.Y.Z-aarch64-apple-darwin.tar.gz`

Each archive packages the executable and license at its root. The checksum
manifest uses lowercase hex and two spaces before the exact asset basename.

Once assets exist, the installer can use an explicitly selected release.
For a private release, pass `--github-cli` using an already authenticated GitHub
CLI, or pass `--release-dir` with a trusted downloaded manifest and tarball:

```bash
bash install.sh --version vX.Y.Z --github-cli
bash install.sh --version vX.Y.Z --release-dir /absolute/path/to/assets
```

The installer verifies the checksum and binary version before replacing the
executable. It neither installs the container runtime nor starts a service.
Release URLs under a private repository require authentication; do not advertise
a public copy-paste Homebrew command until anonymous asset downloads work.

For a release with both publicly downloadable archives, generate the
formula into the Soulsteads tap checkout, then run native
`brew install` and `brew test` before publishing the formula:

```bash
bash packaging/render-formula.sh vX.Y.Z dist/SHA256SUMS > agent-computer.rb
```
