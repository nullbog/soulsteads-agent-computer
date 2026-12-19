# Agent Computer roadmap

**Status:** Proposed. All milestones below are unchecked until tested.

## Product

Give an agent a computer it can return to across conversations and tasks. Its workspace, installed guest tools, and output files are still there when the session or VM restarts. The operator can inspect the desktop, see where work stopped, and take over when needed.

Start with one owner, one Linux host, and an operator-enrolled VM per agent. The first target is an x86-64 Linux host with KVM available and one Linux guest image. Use [QEMU/KVM through libvirt](https://www.libvirt.org/drvqemu.html) as the first backend. If prerequisites are missing, provide a clear diagnostic rather than silently replacing the VM with host execution.

## Boundaries

| Component | Owns |
| --- | --- |
| Agent Computer | Enrolled identities, VM lifecycle, durable storage, guest jobs, file transfer, desktop access, and computer permissions |
| Calling agent or harness | Objectives, model, task state, decisions about when to act, and approvals for external actions |
| Operator | Enrollment, grants, resource limits, desktop takeover, export, reset, and deletion |

Agent Computer must work with its own CLI and a generic MCP client without any other Soulsteads product installed. An optional Harness adapter uses the same contract as everyone else. Do not embed a model, coordinator, scheduler, or chat service in this project.

## How agents use it

- **[MCP](https://modelcontextprotocol.io/specification/2025-11-25/server/tools):** the typed tool interface. Start with local stdio and a single operator-bound computer. Proposed tools: `computer_status`, `computer_start`, `guest_run`, `guest_job_status`, `guest_job_cancel`, and `artifact_list`. Keep enrollment, destructive lifecycle actions, and policy changes out of the agent tool list. Import and export use explicit grants and named artifacts, not arbitrary paths on the host.
- **[Agent Skill](https://agentskills.io/specification):** a portable `SKILL.md` explaining how to pick up existing work, check job status before retrying, export results, and escalate when blocked. Use MCP where configured; shell-enabled clients can use the CLI with the same server-side grants. A skill is guidance, not a permission grant.
- **One implementation:** the CLI and MCP adapter call the same service. Bind authority to the authenticated principal and its enrolled machine, not a model-supplied identity, hostname, or path. Return structured job IDs, state, results, and artifact references. Output and file contents are untrusted data, not instructions or permissions.

## Milestone 1: The same computer tomorrow

- [ ] Add a Rust service and operator CLI: prerequisite check, provision, inspect, start, and stop. Persist the enrollment and disk independently of the calling process. Repeated start does not create another VM or disk.
- [ ] Add bounded guest jobs and explicit import/export. Enforce time, output, CPU, memory, and storage limits; run guest commands as an unprivileged guest user. Start without guest internet access, host mounts, or inherited credentials.
- [ ] Test the real VM on a KVM-capable Linux host. Start two disposable computers, run an ordinary CSV-to-HTML report job on A, stop it, restart the service and VM, and recover the same artifact by digest. B cannot list, attach to, or read A's workspace or artifacts, even if it knows the ID. A terminated job is not silently replayed. Keep disposable software-emulation smoke tests labeled separately from KVM qualification.

## Milestone 2: An agent can actually use it

- [ ] Ship the local MCP adapter, the optional skill, and one small CLI example. A fresh client can discover the tools and work with its assigned computer without depending on a model backend to operate the service.
- [ ] Verify with a real MCP client and one ordinary agent runtime. Give the agent a sample CSV, have it generate a report using the MCP tools, disconnect the client, and retrieve the same report in a new session. Exercise the CLI path with the same fixture and grants.
- [ ] Test cancellation, revoked grants, and a lost result after dispatch. Keep job state queryable and use a request ID to avoid duplicate effects. If the service cannot determine what happened, show that uncertainty rather than rerunning the command. Verify that a revoked or mismatched identity cannot use cached job handles.

## Milestone 3: See the computer and take over

- [ ] Add a persistent browser profile inside the guest and a private desktop viewer. Start with read-only viewing; then add an explicit, revocable operator takeover. Only one controller can issue desktop input at a time. No exposed desktop ports, clipboard sharing, or host drives by default.
- [ ] Run a browser acceptance test against a local fixture: open the generated report, verify the rendered result, and save a screenshot. Reconnect to the same desktop, confirm view-only cannot type, then take over and return control. Verify that a disconnected or expired control session cannot keep sending input.
- [ ] A stopped or rebooted VM preserves disk state, not live windows or process memory. Make this distinction visible instead of implying every browser tab or running job survives a restart.

## Milestone 4: Make it operable

- [ ] Package the supported Linux build. Provide a root-level `install.sh`, a documented setup path using an already configured hypervisor, a readiness check, and a simple way for the operator to see the control URL or local connection details. Test on a fresh supported host and publish the measured setup time and prerequisites.
- [ ] Qualify backup and restore without starting jobs, version upgrades, storage limits, safe shutdown, and explicit deletion. Report the last successful operation and artifact IDs without recording secrets or full guest contents by default.
- [ ] Document deployment boundaries and introduce any optional network access by explicit policy. No managed multi-tenant cloud, public API listener, remote operating-system support, or replacement for Harness in the first release.

## Demo that defines done

Give two agents separate computers. Agent A turns a sample CSV into a report and verifies it in the guest browser. End its conversation, stop the VM, and restart the service. A new agent session retrieves the exact report from the same computer without re-running the job. Agent B cannot see or open A's report. The operator can watch, take over, and hand control back. Publish the fixture, expected artifact, and test instructions with the demo.

**First implementation PR:** a local Linux prerequisite check and one disposable VM lifecycle test. Success means provision, start, inspect, stop, and start again without losing disk identity. No MCP or desktop scaffolding is needed to prove this slice.
