# Changelog

## 0.2.0

- Install the CLI from a checksum-verified native archive on Linux x86-64 or ARM64 and Apple Silicon or Intel Macs. Debian packages are available for both Linux architectures.
- Keep the release license and dependency notices alongside the CLI. Generate a Homebrew formula from the same four archive checksums.
- Verify each release against the exact source revision, Cargo lockfile, runner targets and workflow attempt recorded in `provenance.json`.
- The rootless container lifecycle requires Linux. The optional microVM preview requires an appropriately configured Linux x86-64 host.

## 0.1.0

The developer preview included the local workspace lifecycle, CLI, stdio MCP adapter and offline packaging checks for x86-64 Linux and Apple Silicon.
