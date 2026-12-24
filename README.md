# Soulsteads Agent Computer

[![License: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue)](LICENSE)
[![GitHub Actions checks](https://github.com/soulsteads/soulsteads-agent-computer/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/soulsteads/soulsteads-agent-computer/actions/workflows/ci.yml)
[![Latest GitHub release](https://img.shields.io/github/v/release/soulsteads/soulsteads-agent-computer)](https://github.com/soulsteads/soulsteads-agent-computer/releases/latest)
![Status: early developer preview](https://img.shields.io/badge/status-early%20developer%20preview-yellow)

**[Before you start](#before-you-start) · [Install the CLI](#install-the-cli) · [Create a workspace](#create-your-persistent-workspace) · [Guides](#guides)**

**Give your agent a place to work that outlasts the chat.**

An agent can do useful work in one session and still leave you asking, “Where did it put the report?” Agent Computer gives it a dedicated Linux workspace for inputs, drafts, and finished files. The workspace survives a container stop, so a new session can pick up the files without starting over. You can retrieve work yourself or open a local browser preview to see the same page the agent is using.

## Before you start

- **The CLI and the workspace host are different things.** The CLI is built
  for Linux and macOS on x86-64 and ARM64, but running a workspace requires a
  Linux host with a supported rootless Podman or Docker engine. The macOS CLI
  does not provision that Linux host, an engine, or a VM.
- **No Windows package is published.** Use a Linux host for the workspace
  itself.
- **This is an early developer preview for trusted local agents and
  operators.** The local Linux lifecycle, bounded guest command CLI, and
  workspace-bound stdio MCP adapter are implemented; full desktop access is
  still in development.
- **First success:** install the CLI, run `agent-computer --version`, then on
  the Linux host run `agent-computer doctor` before you create a workspace. A
  `running` status after `init` and `start` means the workspace is ready;
  `stop` preserves its files for the next session.

## What you can do with it

### Pick up a report tomorrow

Give an agent a CSV and ask it to save a short report alongside it. Stop the workspace when you’re done. Tomorrow, restart it and open the saved report or ask a new session to revise it. You don’t need the original chat to get the file back. The workspace keeps the files, not the agent’s memory of the conversation.

### Check the same page your agent sees

Ask the agent to open a saved HTML report and check its layout. In the local Podman browser preview, you can watch the active page, take control to click through it yourself, and hand the same tab back so the agent can continue. The preview opens local workspace pages and mirrors the active page.

### Hand off a result without handing over the whole computer

Say a second agent needs to review just the report. Connect it to that workspace with permission to read that named file, without giving it command access. Workspace status is available by default; running commands, using the browser, and reading saved results are separate permissions.

## Where it fits

Use Agent Computer alongside an agent you already run. You can operate workspaces from the command line or connect an MCP-capable agent. No Soulsteads harness or companion service is required. Use this preview with trusted local agents and operators.

**Status:** Early Linux developer preview. The local Linux lifecycle, bounded guest command CLI, and workspace-bound stdio MCP adapter are implemented. Full desktop access is still in development.

## Install the CLI

[Choose a native archive or Debian package](packaging/README.md) for your host. The CLI is built for Linux and macOS on x86-64 and ARM64. Running a workspace requires a Linux host with a supported rootless engine. The installer leaves your engine and workspace settings alone.

Install the published CLI without cloning the repository:

```bash
(set -o pipefail; curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-computer/main/install.sh | bash)
```

The installer pins v0.2.0, checks the selected archive against the release manifest and installs to `~/.local/bin`. See [release verification and Homebrew](packaging/README.md#homebrew) for alternatives and offline use.

## See the browser handoff

Watch the agent’s browser, take control to check a report or add a note, then hand back the same tab. See [how to try the browser viewer](#watch-or-take-over-from-your-browser).

![Agent Computer’s desktop browser viewer in manual control, showing a sample returns report and the Return to agent button](docs/screenshots/browser-handoff-desktop.png)

*Desktop capture from the browser viewer with a sample report and a local test workspace.*

<a name="try-the-lifecycle-from-source"></a>

## Create your persistent workspace

After installing the released CLI, [set up a named workspace](docs/workspace-guide.md#create-your-persistent-workspace) on your own Linux host. Use rootless Podman or Docker, bring the image your agent needs, and reuse that workspace across sessions. The optional KVM microVM preview needs a compatible Linux host and an operator-prepared guest.

## Guides

- <a name="use-docker-instead"></a><a name="try-a-kvm-microvm"></a>[Docker setup](docs/workspace-guide.md#use-docker-instead) · [KVM microVM](docs/microvm.md)
- <a name="use-it-from-an-mcp-client"></a>[Connect an MCP client](docs/workspace-guide.md#use-it-from-an-mcp-client)
- <a name="work-with-a-browser-inside-the-computer"></a><a name="watch-or-take-over-from-your-browser"></a>[Use the offline browser or try the viewer](docs/workspace-guide.md#watch-or-take-over-from-your-browser)
- <a name="check-a-job-after-a-disconnect"></a><a name="bring-an-input-file-in-and-retrieve-a-saved-report"></a>[Recover a job after disconnect](docs/workspace-guide.md#check-a-job-after-a-disconnect) · [Bring files in and retrieve results](docs/workspace-guide.md#bring-an-input-file-in-and-retrieve-a-saved-report)
- [Roadmap](ROADMAP.md) · [Packaging](packaging/README.md)

[Apache-2.0](LICENSE)

Part of [Soulsteads](https://github.com/soulsteads), team agent infrastructure — see the [full lineup](https://github.com/soulsteads/soulsteads#what-you-can-do).
