# Soulsteads Agent Computer

Give each agent its own computer. It can pick up where it left off, and you can open the same desktop to see what it did.

Agent Computer is a standalone, self-hosted workspace tool built in Rust. Start with a rootless Linux container per agent, a workspace that survives restarts, and a small set of MCP tools. An optional skill teaches agents how to use those tools or the CLI. No Soulsteads harness or other companion service is required.

**Status:** Early Linux developer preview. The local Linux lifecycle, bounded guest command CLI, and workspace-bound stdio MCP adapter are implemented. Full desktop access is still in development.

## Install the CLI

[Choose a native archive or Debian package](packaging/README.md) for your host. The CLI is built for Linux and macOS on x86-64 and ARM64. Running a workspace requires a Linux host with a supported rootless engine. The installer leaves your engine and workspace settings alone.

The [versioned installer](install.sh) accepts an exact release tag or a local bundle for offline use. See [release verification and Homebrew](packaging/README.md#homebrew) and the [changelog](CHANGELOG.md).

## See the browser handoff

Watch the agent’s browser, take control to check a report or add a note, then hand back the same tab. See [how to try the browser viewer](#watch-or-take-over-from-your-browser).

![Agent Computer’s desktop browser viewer in manual control, showing a sample returns report and the Return to agent button](docs/screenshots/browser-handoff-desktop.png)

*Desktop capture from the browser viewer with a sample report and a local test workspace.*

## Try the lifecycle from source

On Linux with Rust 1.88 or later and working **rootless Podman** (the default):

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

See the [roadmap](ROADMAP.md) for what to build first and how to tell when it works.

## Use Docker instead

Use [rootless Docker Engine](https://docs.docker.com/engine/security/rootless/tips/) on Linux with systemd and cgroup v2. Agent Computer uses the current user's local Docker socket at `/run/user/<uid>/docker.sock`, never a rootful or remote context. Preload the same digest-pinned image with your rootless Docker client. Use `agent-computer --runtime docker doctor`, then put `--runtime docker` before every subcommand, including `mcp`. Docker and Podman have separate workspace storage. Docker also requires `/bin/chown` in the guest image to initialize writable volume ownership. Neither daemon is installed by the CLI.

## Try a KVM microVM

On Linux x86-64, try the optional [KVM microVM preview](docs/microvm.md) with an
operator-prepared guest bundle. It boots a separate Linux kernel using QEMU,
keeps the private disk across runs, and has no guest network or host directory
mounts. Docker and Podman remain unchanged. Opt into the same offline
Chromium MCP tools through the dedicated microVM browser port; general command
and artifact tools are not exposed through it.

## Use it from an MCP client

Configure a local stdio server by setting its command to the path to `agent-computer` and its arguments to `["mcp", "example"]`. This exposes only workspace status. When you want the agent to run commands, opt in with `["mcp", "example", "--allow-exec"]`. It cannot choose another workspace or provision one through MCP. Start the workspace with the operator CLI before assigning work.

The adapter uses the [official Rust MCP SDK](https://github.com/modelcontextprotocol/rust-sdk) (`rmcp` 3.16.0). It supports current date-versioned [MCP 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28) discovery and the older initialize-based protocol used by existing clients.

By default the adapter has no network listener. It is intended for a trusted local operator, not remote or mutually untrusted tenants. A timeout or disconnect can leave partial guest effects; inspect the workspace before retrying.

## Check a job after a disconnect

The operator CLI can reserve a job ID before dispatch so reconnecting does not run it twice. Use a private directory on a local host filesystem, outside the workspace, and keep using the same directory, engine, workspace and job ID.

```bash
mkdir -m 700 "$HOME/agent-computer-receipts"
agent-computer job run "$HOME/agent-computer-receipts" example report-1 -- /bin/ls -la
agent-computer job status "$HOME/agent-computer-receipts" example report-1
```

Status does not contact the runtime. `runtime_exited` records the runtime command’s exit code, not proof that the intended output is correct. `outcome_unknown` means that no exit was recorded; the command may still be running, may have changed files, or may not have started. Inspect the workspace before deciding whether to start new work. Receipts store neither the command nor its output. Save files to the workspace and retrieve them as artifacts. Keep receipt directories on stable, operator-controlled storage; replacing or deleting one removes its no-replay history. This is not background execution or cancellation.

To let a client read one receipt after reconnecting, the operator can start `agent-computer mcp example --read-job "$HOME/agent-computer-receipts" report-1`. This opts that connection into the no-argument `job_status` tool; it cannot select another job, read a host file, or start a command. MCP startup still verifies the workspace, but reading a receipt does not require a running container. For the saved output itself, opt into a separate `--read-artifact` filename.

## Bring an input file in and retrieve a saved report

From your local terminal, use `agent-computer artifact import example input.csv < input.csv`. This copies one UTF-8 file (up to 32 KiB) into the workspace by name, without mounting a host folder or replacing existing files. This is an operator CLI action, not an MCP tool. Do not use it to pass credentials. If a transfer is interrupted, check the workspace before retrying.

Use a trusted image with `/bin/mktemp`, `/bin/cat`, `/bin/wc`, `/bin/ln` with `-T`, and standard cleanup utilities for import.

An operator can run `agent-computer artifact read example report.txt` to retrieve the exact UTF-8 bytes of a saved report. To let a new MCP session read just that file without giving it command access, configure `["mcp", "example", "--read-artifact", "report.txt"]` and call `artifact_read` with no arguments. Start the workspace first if it is stopped. The file remains on the workspace volume; reading it does not run the original job again.

For a PNG, PDF, or other binary file, add `--binary` to import up to 2 MiB: `agent-computer artifact import example chart.png --binary < chart.png`. To copy a file back, run `agent-computer artifact export example chart.png > exported.png`. These operator-only commands preserve the bytes and don’t add MCP permissions. Choose a new local output filename; your shell opens it before Agent Computer runs.

Use a guest image with `/bin/sh`, `/bin/readlink`, and `/bin/head`. Each command accepts a single regular file in the workspace root. Links, directories, and paths outside the workspace are refused. Text reads and imports without `--binary` still require UTF-8 and are limited to 32 KiB. The grant is for a filename, not an immutable snapshot; treat its contents as untrusted data and do not grant access to secrets.

## Work with a browser inside the computer

Use a trusted workspace image containing `/usr/bin/chromium`. Check it with `agent-computer browser status example`. For a local `report.html`, use `agent-computer browser render example reports report.html`. Chromium launches with its own named profile under the workspace, renders the local file, and exits. It returns bounded DOM output and uses no remote debugging listener. The browser's sandbox remains enabled; if an image cannot launch with the sandbox, this command reports the failure.

For interactive control, pass `--allow-browser` after the workspace name in the MCP arguments. This does not enable the general guest command tool:

| Tool | What it does |
| --- | --- |
| `browser_open` | Start live Chromium using a named profile and a local HTML file. |
| `browser_inspect` | Return the title, URL, focus, viewport, and a bounded accessibility tree. |
| `browser_screenshot` | Return a 1024×768 viewport PNG as MCP image content. |
| `browser_press_key` | Tab through controls, use arrow keys, or activate the focused control with Enter or Space. Browser-wide shortcuts are not supported. |
| `browser_click`, `browser_type`, `browser_scroll` | Click viewport coordinates, insert text at focus, or scroll. |
| `browser_tab_open`, `browser_tab_list`, `browser_tab_select`, `browser_tab_close` | Manage up to four local tabs; select one before inspecting or interacting with it. |
| `browser_navigate`, `browser_close` | Open another workspace HTML file in the active tab, or close Chromium. |

Live tabs and their numeric IDs are scoped to one MCP connection. Its browser profile stays on the workspace volume. Controls use a private DevTools pipe with no listening port, no host browser profile, and no disabled Chromium sandbox. This is an offline local-file preview; public internet browsing is not included.

### Watch or take over from your browser

On Linux with rootless Podman, add `--browser-web` to the same MCP command
that runs the agent’s Chromium session:

```bash
agent-computer mcp example --allow-browser --browser-web /path/to/private-dir/browser.key
```

Use a new key-file path in a private **host** directory outside the workspace.
Open the loopback URL printed in the MCP server’s stderr and paste the key
from that file. The viewer shows the active page while the agent works.
**Take control** pauses the agent’s browser tools, including screenshots and
inspection. **Return to agent** hands back the same tab. Closing the viewer
or disconnecting never silently gives the agent control.

This preview mirrors the active page, not all of Chromium’s desktop chrome.
It uses periodic screenshots, supports clicks, text and basic keys, and has
no public listener or shared clipboard. It requires a browser-only MCP
session: don’t give the agent another way to access the same workspace or
profile during handoff. The viewer ends when that MCP session ends; use a
fresh key-file path for the next launch. Docker and KVM viewer support are
not included in this first slice.
