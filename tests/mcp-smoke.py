#!/usr/bin/env python3
"""Exercise the installed MCP stdio entry point, optionally with real Podman."""
import base64
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def session(binary, workspace, env, *, allow_exec=False, allow_browser=False, verify=None):
    args = [binary, "--runtime", runtime, "mcp", workspace] + (["--allow-exec"] if allow_exec else []) + (["--allow-browser"] if allow_browser else [])
    with subprocess.Popen(
        args, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE, text=True,
    ) as child:
        counter = 0

        def request(method, params=None, notify=False):
            nonlocal counter
            counter += 1
            message = {"jsonrpc": "2.0", "method": method}
            if not notify:
                message["id"] = counter
            if params is not None:
                message["params"] = params
            child.stdin.write(json.dumps(message) + "\n")
            child.stdin.flush()
            if notify:
                return None
            line = child.stdout.readline()
            assert line, child.stderr.read()
            result = json.loads(line)
            assert result["id"] == counter, result
            return result["result"]

        assert request("initialize", {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "smoke", "version": "1"},
        })["protocolVersion"] == "2025-11-25"
        request("notifications/initialized", notify=True)
        assert [t["name"] for t in request("tools/list")["tools"]] == (
            (["computer_status", "guest_run"] if allow_exec else ["computer_status"])
            + (["browser_status", "browser_render", "browser_open", "browser_navigate",
                "browser_inspect", "browser_screenshot", "browser_click", "browser_type",
                "browser_scroll", "browser_close"] if allow_browser else [])
        )
        assert not request("tools/call", {"name": "computer_status"})["isError"]
        assert request("tools/call", {
            "name": "computer_status", "arguments": {"workspace": "other"}
        })["isError"]
        result = request("tools/call", {
            "name": "guest_run", "arguments": {"argv": ["/bin/echo", "mcp-ok"]}
        })
        if allow_exec:
            assert not result["isError"], result
            assert json.loads(result["content"][0]["text"])["stdout"] == "mcp-ok\n"
        else:
            assert result["isError"]
        if allow_browser:
            probe = request("tools/call", {"name": "browser_status"})
            assert not probe["isError"], probe
            assert "Chromium" in json.loads(probe["content"][0]["text"])["stdout"]
            result = request("tools/call", {"name": "browser_render", "arguments": {
                "profile": "test", "file": "report.html"
            }})
            assert not result["isError"], result
            assert "<p>report</p>" in json.loads(result["content"][0]["text"])["stdout"]
            denied = request("tools/call", {"name": "browser_render", "arguments": {
                "profile": "test", "file": "https://example.invalid"
            }})
            assert denied["isError"]
            def browser(name, **arguments):
                return request("tools/call", {"name": "browser_" + name, "arguments": arguments})

            assert browser("inspect")["isError"]
            assert browser("open", profile="test", file="https://example.invalid")["isError"]
            assert not browser("open", profile="test", file="report.html")["isError"]
            assert browser("open", profile="test", file="report.html")["isError"]
            view = json.loads(browser("inspect")["content"][0]["text"])
            assert view["page"]["activeElement"] == "BODY"
            assert view["nodes"] == [{"role":"textbox","name":"Report form"}]
            assert browser("click", x=1024, y=1)["isError"]
            assert not browser("click", x=42, y=70)["isError"]
            assert not browser("type", text="local fixture input")["isError"]
            focused = json.loads(browser("inspect")["content"][0]["text"])
            assert focused["page"]["activeElement"] == "INPUT"
            assert "value" not in focused["nodes"][0]
            assert not browser("scroll", delta_y=400)["isError"]
            shot = browser("screenshot")["content"][0]
            assert shot["type"] == "image" and shot["mimeType"] == "image/png"
            assert base64.b64decode(shot["data"]).startswith(b"\x89PNG\r\n\x1a\n")
            assert not browser("navigate", file="next.html")["isError"]
            assert not browser("close")["isError"]
            assert browser("screenshot")["isError"]
        if verify:
            verify(request)
        child.stdin.close()
        assert child.wait(timeout=5) == 0, child.stderr.read()


binary = str(Path(sys.argv[1]).resolve())
runtime = sys.argv[3] if len(sys.argv) > 3 else "podman"
if len(sys.argv) >= 3:
    workspace = sys.argv[2]
    session(binary, workspace, os.environ.copy())
    session(binary, workspace, os.environ.copy(), allow_exec=True)
    print("Verified MCP stdio against a local rootless container runtime.")
else:
    with tempfile.TemporaryDirectory() as root:
        p = Path(root) / "podman"
        p.write_text(
            '#!/bin/sh\n'
            '[ "$1" = --remote=false ] || exit 41\nshift\n'
            'if [ "$1" = exec ] && [ "$2" = -i ]; then shift 2; exec python3 "$AC_FAKE_CHROMIUM" "$@"; fi\n'
            'case "$* " in\n'
            '  "info --format {{.Host.Security.Rootless}} ") echo true;;\n'
            '  "info --format {{.Host.CgroupsVersion}} ") echo v2;;\n'
            '  *"index .Config.Labels "*"soulsteads-ac-example ") echo example;;\n'
            '  *"index .Labels "*"soulsteads-ac-example-data ") echo example;;\n'
            '  "container inspect --format {{.State.Running}} soulsteads-ac-example ") echo true;;\n'
            '  "exec --user=1000:1000 --workdir=/workspace soulsteads-ac-example /bin/timeout -k 2 30 /bin/echo mcp-ok ") echo mcp-ok;;\n'
            '  "exec --user=1000:1000 --workdir=/workspace soulsteads-ac-example /bin/timeout -k 2 30 /usr/bin/chromium --version ") echo "Chromium fixture";;\n'
            '  "exec --user=1000:1000 --workdir=/workspace soulsteads-ac-example /bin/timeout -k 2 30 /usr/bin/chromium --headless --no-first-run --dump-dom --user-data-dir=/workspace/.agent-computer-browser/test file:///workspace/report.html ") echo "<p>report</p>";;\n'
            '  *) printf "%s" "$*" >&2; exit 42;;\nesac\n'
        )
        p.chmod(0o700)
        env = os.environ | {"PATH": root + os.pathsep + os.environ["PATH"], "AC_FAKE_CHROMIUM": str(Path(__file__).with_name("fake-chromium.py").resolve())}
        session(binary, "example", env)
        session(binary, "example", env, allow_exec=True)
        session(binary, "example", env, allow_browser=True)
        print("Verified MCP stdio routing and opt-in with a Podman test double, not a real container.")
