# Soulsteads Agent Computer

Give each agent its own computer. It can pick up where it left off, and you can open the same desktop to see what it did.

Agent Computer is planned as a standalone, self-hosted workspace built in Rust. Start with a rootless Linux container per agent, a workspace that survives restarts, and a small set of MCP tools. An optional skill teaches agents how to use those tools or the CLI. No Soulsteads harness or other companion service is required.

**Status:** Early Linux developer preview. The local Linux lifecycle, bounded guest command CLI, and workspace-bound stdio MCP adapter are implemented. Desktop access and a published release are not ready.

## Try the lifecycle from source

On Linux with Rust 1.85 or later and working **rootless Podman** (the default):

```bash
cargo build --locked
target/debug/agent-computer doctor
podman pull docker.io/library/busybox:1.37.0
image=$(podman image inspect --format '{{index .RepoDigests 0}}' docker.io/library/busybox:1.37.0)
target/debug/agent-computer init example "$image"
target/debug/agent-computer start example
target/debug/agent-computer status example
target/debug/agent-computer exec example -- /bin/ls -la
target/debug/agent-computer stop example
```

`init` requires an explicitly preloaded digest-pinned image. The lifecycle commands do not pull images or delete workspace data. The preview uses your local Podman user account and is not an API for untrusted tenants. Do not give an untrusted agent unrestricted access to your host login.

For trusted shell-enabled agents, see the [Agent Computer skill](skills/agent-computer/SKILL.md). For the versioned Bash installer and Homebrew formula workflow, see [packaging](packaging/README.md). A native Mac binary alone cannot run Linux workspaces.

The planned install paths are Homebrew and one root-level `install.sh`. Neither is available yet.

See the [roadmap](ROADMAP.md) for what to build first and how to tell when it works.

## Use Docker instead

Use [rootless Docker Engine](https://docs.docker.com/engine/security/rootless/tips/) on Linux with systemd and cgroup v2. Agent Computer uses the current user's local Docker socket at `/run/user/<uid>/docker.sock`, never a rootful or remote context. Preload the same digest-pinned image with your rootless Docker client. Use `agent-computer --runtime docker doctor`, then put `--runtime docker` before every subcommand, including `mcp`. Docker and Podman have separate workspace storage. Docker also requires `/bin/chown` in the guest image to initialize writable volume ownership. Neither daemon is installed by the CLI.

## Use it from an MCP client

Configure a local stdio server by setting its command to the path to `agent-computer` and its arguments to `["mcp", "example"]`. This exposes only workspace status. When you want the agent to run commands, opt in with `["mcp", "example", "--allow-exec"]`. It cannot choose another workspace or provision one through MCP. Start the workspace with the operator CLI before assigning work.

The adapter has no network listener. It is intended for a trusted local operator, not remote or mutually untrusted tenants. A timeout or disconnect can leave partial guest effects; inspect the workspace before retrying.
