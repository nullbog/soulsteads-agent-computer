# Soulsteads Agent Computer

**Give your agent a place to work that outlasts the chat.**

An agent can do useful work in one session and still leave you asking, “Where did it put the report?” Agent Computer gives it a dedicated Linux workspace for inputs, drafts, and finished files. The workspace survives a container stop, so a new session can pick up the files without starting over. You can retrieve work yourself or open a local browser preview to see the same page the agent is using.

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

The [versioned installer](install.sh) accepts an exact release tag or a local bundle for offline use. See [release verification and Homebrew](packaging/README.md#homebrew) and the [changelog](CHANGELOG.md).

## See the browser handoff

Watch the agent’s browser, take control to check a report or add a note, then hand back the same tab. See [how to try the browser viewer](#watch-or-take-over-from-your-browser).

![Agent Computer’s desktop browser viewer in manual control, showing a sample returns report and the Return to agent button](docs/screenshots/browser-handoff-desktop.png)

*Desktop capture from the browser viewer with a sample report and a local test workspace.*

## Try the lifecycle from source

Start with the [rootless Podman quickstart](docs/workspace-guide.md#try-the-lifecycle-from-source). The quickstart uses a Linux host. Docker is an alternative. The optional KVM microVM preview needs a compatible Linux host and an operator-prepared guest.

## Guides

- <a name="use-docker-instead"></a><a name="try-a-kvm-microvm"></a>[Docker setup](docs/workspace-guide.md#use-docker-instead) · [KVM microVM](docs/microvm.md)
- <a name="use-it-from-an-mcp-client"></a>[Connect an MCP client](docs/workspace-guide.md#use-it-from-an-mcp-client)
- <a name="work-with-a-browser-inside-the-computer"></a><a name="watch-or-take-over-from-your-browser"></a>[Use the offline browser or try the viewer](docs/workspace-guide.md#watch-or-take-over-from-your-browser)
- <a name="check-a-job-after-a-disconnect"></a><a name="bring-an-input-file-in-and-retrieve-a-saved-report"></a>[Recover a job after disconnect](docs/workspace-guide.md#check-a-job-after-a-disconnect) · [Bring files in and retrieve results](docs/workspace-guide.md#bring-an-input-file-in-and-retrieve-a-saved-report)
- [Roadmap](ROADMAP.md) · [Packaging](packaging/README.md)

[Apache-2.0](LICENSE)
