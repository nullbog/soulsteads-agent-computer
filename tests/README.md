# Agent Computer qualification

There are separate checks for the Rust/MCP boundary, real container persistence, and the browser. Passing one does not count as passing the others.

## Real Linux workspaces

Use disposable workspaces on a rootless Linux host. Build with `cargo build --locked` and run `target/debug/agent-computer --runtime <podman-or-docker> doctor` for the engine under test. For Docker, an existing rootless daemon with systemd and cgroup v2 is required. Do not use a rootful Docker socket.

Preload the trusted BusyBox fixture image in that same engine and supply its fully qualified local digest. The script creates and cleans up two uniquely named workspaces and a negative-control volume. It does not install a runtime, require an account, or touch existing workspaces. Run it from the repository root once for each engine:

```bash
bash tests/podman-lifecycle.sh "$PWD/target/debug/agent-computer" "$IMAGE_DIGEST" podman
bash tests/podman-lifecycle.sh "$PWD/target/debug/agent-computer" "$IMAGE_DIGEST" docker
```

The script builds a report through an operator job, then checks the exit receipt and exact report bytes after restarting and replacing the container. The same job ID must be refused after replacement, and a separate file inside the workspace must still show exactly one dispatch. It tests workspace separation and reconnects through MCP. To repeat the readback with the official Python SDK, install `mcp==1.26.0` in a disposable Python 3.11+ virtual environment and set `AC_MCP_SDK_PYTHON` to that environment's Python executable. This runs separate read-only MCP sessions before and after replacement, verifies the other workspace cannot read the report, and checks that a session cannot replace its approved filename or workspace. This is a controlled container restart, not a host reboot or an interrupted-job recovery test.

## Fixtures and browser

Running `python3 tests/mcp-smoke.py target/debug/agent-computer` without a workspace uses a local test double. Set `AC_MCP_SDK_PYTHON` here to test an actual SDK client against the compiled server without a real engine.

Install Pillow in the disposable test environment for screenshot pixel checks. It is not needed by the standalone non-browser SDK modes.

`tests/chromium-pipe-smoke.py` tests Chrome itself in an offline disposable environment, not Chrome inside these containers. The BusyBox fixture does not contain Chromium. To claim full browser qualification, use a browser-capable trusted image and exercise the browser MCP calls on each real, isolated runtime without disabling the browser sandbox.

To run the browser MCP check, first start a **disposable** workspace built from a trusted local Chromium-capable image for the engine being tested. The image must provide `/usr/bin/chromium` and the normal guest utilities. Use an empty workspace named `browser-qa` and set `RUNTIME` to `podman` or `docker`:

```bash
bin="$PWD/target/debug/agent-computer"
"$bin" --runtime "$RUNTIME" artifact import browser-qa report.html < tests/fixtures/browser-report.html
"$bin" --runtime "$RUNTIME" artifact import browser-qa next.html < tests/fixtures/browser-next.html
"$AC_MCP_SDK_PYTHON" tests/mcp-sdk-smoke.py "$bin" browser-qa --runtime "$RUNTIME" --browser
```

The SDK checks tab routing, focus, typing, key presses, and viewport PNG dimensions and pixels before and after typing and switching tabs without enabling guest commands. The test double supplies synthetic frames to exercise the SDK path when Pillow is installed. A static screenshot fails the direct Chromium test’s negative control. Only a run in the actual Chromium-capable workspace qualifies an engine.
