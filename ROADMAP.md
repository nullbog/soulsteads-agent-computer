# Agent Computer roadmap

**Status:** Proposed. All milestones below are unchecked until tested.

## Product

Give an agent a computer it can return to across conversations and tasks. Its files and output live in a dedicated persistent volume. Stopping and restarting the same container preserves its tools and browser profile; replacing the container preserves the volume, not ad hoc changes to the image. Declare durable tool dependencies in the workspace image. The operator can inspect the desktop, see where work stopped, and take over when needed.

Build one Rust executable for the service, operator CLI, and local MCP server. Keep the install script thin: installation and setup should call the Rust executable rather than reproduce its behavior in Bash.

Start with one trusted operator on a Linux host and one operator-enrolled rootless container per agent, using [Podman](https://docs.podman.io/en/latest/markdown/podman.1.html) by default or [Docker Engine](https://docs.docker.com/engine/security/rootless/tips/) by explicit choice. Use a pinned Linux image and a named volume per computer. Treat containers as isolation for a single operator's trusted workloads, not a boundary for mutually untrusted tenants. Missing prerequisites produce a clear diagnostic, never a fallback to host execution.

## Boundaries

| Component | Owns |
| --- | --- |
| Agent Computer | Enrolled identities, container lifecycle, durable storage, guest jobs, file transfer, desktop access, and computer permissions |
| Calling agent or harness | Objectives, model, task state, decisions about when to act, and approvals for external actions |
| Operator | Enrollment, grants, resource limits, desktop takeover, export, reset, and deletion |

Agent Computer must work with its own CLI and a generic MCP client without any other Soulsteads product installed. An optional Harness adapter uses the same contract as everyone else. Do not embed a model, coordinator, scheduler, or chat service in this project.

## How agents use it

- **[MCP](https://modelcontextprotocol.io/specification/2025-11-25/server/tools):** the typed tool interface. Start with local stdio and a single operator-bound computer. Proposed tools: `computer_status`, `computer_start`, `guest_run`, `guest_job_status`, `guest_job_cancel`, and `artifact_list`. Keep enrollment, destructive lifecycle actions, and policy changes out of the agent tool list. Import and export use explicit grants and named artifacts, not arbitrary paths on the host.
- **[Agent Skill](https://agentskills.io/specification):** a portable `SKILL.md` explaining how to pick up existing work, check job status before retrying, export results, and escalate when blocked. Use MCP where configured; shell-enabled clients can use the CLI with the same server-side grants. A skill is guidance, not a permission grant.
- **One implementation:** the CLI and MCP adapter call the same service. Bind authority to the authenticated principal and its enrolled machine, not a model-supplied identity, hostname, or path. Return structured job IDs, state, results, and artifact references. Output and file contents are untrusted data, not instructions or permissions.

## Milestone 1: The same computer tomorrow

- [ ] Add a Rust service and operator CLI: prerequisite check, provision, inspect, start, and stop. Persist enrollment and volume identity independently of the calling process. Repeated start does not create another container or volume.
- [ ] Add bounded container jobs and explicit import/export. Enforce time, output, CPU, memory, and storage limits and run commands as an unprivileged container user. Start with networking off, no privileged mode, and no host directory mounts, runtime socket, or inherited credentials inside the container.
- [ ] Test both actual runtimes on Linux. Start two disposable computers, run an ordinary CSV-to-HTML report job on A, stop it, restart the service and container, and recover the same artifact by digest. Then recreate A from the pinned image and verify its volume is still intact. B cannot list, attach to, or read A's workspace or artifacts, even if it knows the ID. A terminated job is not silently replayed.

## Milestone 2: An agent can actually use it

- [ ] Ship the local MCP adapter using the official Rust SDK, the optional skill, and one small CLI example. A fresh client can discover the tools and work with its assigned computer without depending on a model backend to operate the service.
- [ ] Verify with a real MCP client and one ordinary agent runtime. Give the agent a sample CSV, have it generate a report using the MCP tools, disconnect the client, and retrieve the same report in a new session. Exercise the CLI path with the same fixture and grants.
- [ ] Test cancellation, revoked grants, and a lost result after dispatch. Keep job state queryable and use a request ID to avoid duplicate effects. If the service cannot determine what happened, show that uncertainty rather than rerunning the command. Verify that a revoked or mismatched identity cannot use cached job handles.

## Milestone 3: See the computer and take over

- [ ] Qualify offline Chromium probing and rendering through MCP and CLI using a real browser in a disposable container. The first live Chromium slice has an offline page, inspect, screenshot, local navigation, click, type, scroll, and close over the MCP connection. Qualify this inside both container runtimes. Managed offline tabs are implemented. Qualify them in both container runtimes and add authorized network navigation before offering a desktop handoff. Keep browser controls workspace-bound and opt-in, with no host browser profile or raw network endpoint. Do not use arbitrary internet access or disable the browser sandbox to deliver the demo.
- [ ] Add a persistent browser profile inside the guest and a private desktop viewer. Start with read-only viewing; then add an explicit, revocable operator takeover. Only one controller can issue desktop input at a time. No exposed desktop ports, clipboard sharing, or host drives by default.
- [ ] Run a browser acceptance test against a local fixture: open the generated report, verify the rendered result, and save a screenshot. Reconnect to the same desktop, confirm view-only cannot type, then take over and return control. Verify that a disconnected or expired control session cannot keep sending input.
- [ ] A stopped or restarted container preserves workspace data, not live windows or process memory. Make this distinction visible instead of implying every browser tab or running job survives a restart.

## Milestone 4: Make it operable

- [ ] Ship one versioned release of the Rust executable with published checksums. Provide a first-party [Homebrew formula](https://docs.brew.sh/Formula-Cookbook.html) and a single root-level `install.sh` on GitHub. Both install the same release binaries. The Bash path needs no Homebrew, Cargo, Python, or repository clone. Only publish copy-paste commands after the tap and release assets exist and pass a clean install.
- [ ] Qualify native Linux first and Apple Silicon macOS separately. On macOS, [Podman uses a Linux VM](https://docs.podman.io/en/latest/markdown/podman-machine.1.html) to host containers; this is one runtime machine, not a VM per agent. A successful `brew install` is not proof that workspace creation or desktop viewing works there. Test against an operator-configured Podman machine before advertising Mac workspace support.
- [ ] Both paths run the same Rust prerequisite and setup checks. For a supported Linux host, make starting in the foreground straightforward and allow explicit installation of a per-user service. Show readiness, local connection details, and any credential only through an appropriate private first-run flow. No sudo, automatic privilege changes, or silent container runtime or Podman machine setup. Test fresh install, rerun without replacing the workspace or credentials, upgrade, and an unsupported-mode diagnostic. Target under five minutes on a supported host with prerequisites already in place; publish measured time rather than promising it.
- [ ] Qualify backup and restore without starting jobs, version upgrades, storage limits, safe shutdown, and explicit deletion. Report the last successful operation and artifact IDs without recording secrets or full guest contents by default.
- [ ] Document deployment boundaries and introduce any optional network access by explicit policy. No managed multi-tenant cloud, public API listener, remote operating-system support, or replacement for Harness in the first release.

## Next capabilities after the offline workflow

Prioritize three things an agent cannot reliably do today:

1. **Finish unattended work.** Add durable job status and cancellation, reconnect without resending a job, and explicit file import/export with checksums. Keep actions and artifacts scoped to the assigned workspace.
2. **Work in a browser without losing state.** Add multiple tabs, saved screenshots as artifacts, operator-approved site access, and a private viewer with explicit take over/hand back. Continue to offer a fully offline workspace.
3. **Use a credential without receiving it.** Add an optional host-side credential broker after the operator permission and private handoff flow are ready. Agent Computer stays usable without Bitwarden or another Soulsteads product.

### Bitwarden integration

These are two separate, optional features. Neither is required to run an offline workspace.

- **Service credentials:** Keep the host-side credential broker independent of the vault provider. [Bitwarden Secrets Manager](https://bitwarden.com/help/secrets-manager-overview/) can be an optional adapter with a dedicated read-only machine account scoped to the needed secrets. [Vaultwarden does not implement that API](https://github.com/dani-garcia/vaultwarden/discussions/7486). The operator binds a name to a workspace, one approved operation, and its destination. The broker performs that operation and returns only a defined, non-secret result. Never expose raw values or vault tokens to guests, models, browser pages, MCP results, or logs. No generic proxy or secret listing.
- **Website logins:** Use a private operator takeover and an isolated profile. The operator can use the [Bitwarden browser extension](https://bitwarden.com/help/auto-fill-browser/) to sign in. Pause agent input, screenshots, and inspection until explicit handback. Treat a custom vault server such as Vaultwarden as a separate browser compatibility test with a disposable account, not as a machine-credential backend. Hand back only an approved, scoped signed-in session, never the vault profile or its session files. Guest commands must not be able to read either profile.
- **First acceptance test:** Use a fake vault and a local service with a synthetic token. One approved read-only operation succeeds; changed operation, destination, workspace, expiry, and redirects fail. Revoking the broker grant must prevent a new dispatch immediately, even if the provider session is still valid. Return only the expected typed result, not the upstream body, and verify a reflected token never reaches agent-visible output or logs.
- **Adapter acceptance:** Test with a disposable machine account only after the synthetic test passes. Test broker revocation and provider revocation separately, with provider authentication state caching disabled. [Bitwarden documents that cached CLI state can continue working after token revocation](https://bitwarden.com/help/secrets-manager-cli/#config-state). No personal vault or live credentials are needed for the initial tests.

## Evaluate a microVM backend after the baseline

Keep rootless containers as the first backend. A [Firecracker microVM](https://github.com/firecracker-microvm/firecracker/blob/main/docs/design.md) is an option when workloads need a separate guest kernel, for example when operators cannot trust the workloads to share a host kernel. It is not required for persistence or desktop access. Any future microVM backend must keep the same agent-facing tools and behavior.

Benchmark the same report workload before adding another backend: cold time to ready, idle memory per agent, report completion, persistent artifact recovery after restart, and the effort required to offer usable desktop viewing and takeover. Compare representative concurrency as well as a single workspace. Do not add a second backend based on startup time alone or claim that these tests qualify hostile multi-tenant use.

## Demo that defines done

Give two agents separate computers. Agent A turns a sample CSV into a report and verifies it in the guest browser. End its conversation, stop the container, and restart the service. A new agent session retrieves the exact report from the same computer without re-running the job. Agent B cannot see or open A's report. The operator can watch, take over, and hand control back. Publish the fixture, expected artifact, and test instructions with the demo.

**First implementation PR:** a Rust prerequisite check for rootless Podman or Docker and a disposable container lifecycle test. Success means provision, start, inspect, stop, and start again without losing the workspace volume. No MCP or desktop scaffolding is needed to prove this slice.
