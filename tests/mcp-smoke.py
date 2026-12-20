#!/usr/bin/env python3
"""Exercise the installed MCP stdio entry point, optionally with real Podman."""
import base64
import json
import os
from pathlib import Path
import subprocess
import http.client
import re
import socket
import stat
import sys
import tempfile


def session(binary, workspace, env, *, allow_exec=False, allow_browser=False, artifact=None, expected=None, verify=None, viewer_key=None):
    args = [binary, "--runtime", runtime, "mcp", workspace] + (["--allow-exec"] if allow_exec else []) + (["--allow-browser"] if allow_browser else [])
    if artifact is not None:
        args += ["--read-artifact", artifact]
    if viewer_key is not None:
        args += ["--browser-web", str(viewer_key)]
    with subprocess.Popen(
        args, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.PIPE, text=True,
    ) as child:
        if viewer_key is not None:
            line = child.stderr.readline()
            match = re.fullmatch(r"Agent Computer Browser: http://127\.0\.0\.1:(\d+)/ .*", line.rstrip())
            assert match, line
            port = int(match[1])
            key = viewer_key.read_text().strip()
            assert re.fullmatch(r"[0-9a-f]{64}", key)
            assert stat.S_IMODE(viewer_key.stat().st_mode) == 0o600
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
            ["computer_status"]
            + (["artifact_read"] if artifact is not None else [])
            + (["guest_run"] if allow_exec else [])
            + (["browser_status", "browser_render", "browser_open", "browser_navigate",
                "browser_inspect", "browser_screenshot", "browser_click", "browser_type", "browser_press_key",
                "browser_scroll", "browser_close", "browser_tab_open", "browser_tab_list",
                "browser_tab_select", "browser_tab_close"] if allow_browser else [])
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
        art = request("tools/call", {"name": "artifact_read"})
        if expected is not None:
            assert not art["isError"], art
            received = json.loads(art["content"][0]["text"])
            assert received == {"filename": artifact, "text": expected}, received
        else:
            assert art["isError"], art
        for override in [{"workspace": "other"}, {"filename": "private.txt"}]:
            assert request("tools/call", {"name": "artifact_read", "arguments": override})["isError"]
        if not allow_browser:
            assert request("tools/call", {"name":"browser_press_key","arguments":{"key":"Tab"}})["isError"]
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
            assert browser("press_key", key="Tab")["isError"]
            assert browser("open", profile="test", file="https://example.invalid")["isError"]
            assert not browser("open", profile="test", file="report.html")["isError"]
            if viewer_key is not None:
                verify_viewer(port, key, browser)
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
            def value(name, **arguments):
                response = browser(name, **arguments)
                assert not response["isError"], response
                return json.loads(response["content"][0]["text"])

            assert value("tab_list") == {"active_tab": 1, "tabs": [1]}
            assert browser("tab_close", tab=1)["isError"]
            assert browser("tab_open", file="https://example.invalid")["isError"]
            assert value("tab_open", file="next.html")["active_tab"] == 2
            assert value("inspect")["page"]["activeElement"] == "BODY"
            assert value("inspect")["page"]["url"].endswith("/next.html")
            for wrong in ({"key":"Ctrl+L"}, {"key":123}, {}, {"key":"Tab","tab":1}):
                assert browser("press_key", **wrong)["isError"]
            assert value("press_key", key="Tab") == {"pressed":True,"active_tab":2}
            assert value("inspect")["page"]["activeElement"] == "INPUT"
            assert value("tab_select", tab=1)["active_tab"] == 1
            assert value("inspect")["page"]["activeElement"] == "INPUT"
            assert value("inspect")["page"]["url"].endswith("/report.html")
            assert value("press_key", key="Shift+Tab") == {"pressed":True,"active_tab":1}
            assert value("inspect")["page"]["activeElement"] == "BODY"
            for expected in (3, 4):
                assert value("tab_open", file="next.html")["active_tab"] == expected
            assert browser("tab_open", file="next.html")["isError"]
            assert browser("tab_select", tab=999)["isError"]
            assert value("tab_close", tab=4) == {"closed_tab": 4, "active_tab": 1}
            assert browser("tab_select", tab=4)["isError"]
            assert value("tab_open", file="next.html")["active_tab"] == 5
            assert value("tab_list") == {"active_tab": 5, "tabs": [1, 2, 3, 5]}
            assert value("tab_close", tab=2) == {"closed_tab": 2, "active_tab": 5}
            assert browser("tab_open", file="missing.html")["isError"]
            assert value("tab_list") == {"active_tab": 5, "tabs": [1, 3, 5]}
            assert value("inspect")["page"]["url"].endswith("/next.html")
            assert not browser("navigate", file="next.html")["isError"]
            assert not browser("close")["isError"]
            assert browser("screenshot")["isError"]
        if verify:
            verify(request)
        child.stdin.close()
        assert child.wait(timeout=5) == 0, child.stderr.read()



def verify_viewer(port, key, browser):
    origin = f"http://127.0.0.1:{port}"

    def send(op=None, *, expected=200, headers=None, **params):
        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        request_headers = ({"Origin": origin, "Authorization": "Bearer " + key,
                            "Content-Type": "application/json"} | (headers or {}))
        try:
            connection.request("GET" if op is None else "POST", "/" if op is None else "/api",
                               None if op is None else json.dumps({"op": op, **params}),
                               request_headers)
            response = connection.getresponse()
            body = response.read()
            assert response.status == expected, (op, response.status, body[:300])
            if expected == 200:
                assert response.getheader("Cache-Control") == "no-store"
                assert "frame-ancestors 'none'" in response.getheader("Content-Security-Policy")
            return json.loads(body) if op is not None else body
        finally:
            connection.close()

    assert b"Take control" in send()
    send(expected=403, headers={"Host": "wrong.example"})
    send("frame", expected=403, headers={"Origin": "http://example.invalid"})
    send("frame", expected=403, headers={"Authorization": "Bearer " + "0" * 64})
    first = send("frame")
    assert first["tab"] == 1 and not first["manual"]
    assert first["png"] == browser("screenshot")["content"][0]["data"]
    send("click", expected=409, x=42, y=70, tab=1)
    epoch = send("take")["epoch"]
    # New HTTP connections can watch, but reconnect does not return control.
    assert send("frame")["manual"]
    assert send("frame")["epoch"] == epoch
    for name, args in (("inspect", {}), ("screenshot", {}), ("tab_list", {}),
                       ("type", {"text":"should not appear"}), ("close", {}),
                       ("render", {"profile":"test","file":"report.html"})):
        denied = browser(name, **args)
        assert denied["isError"], denied
    send("click", expected=409, x=42, y=70, tab=2, epoch=epoch)
    send("click", x=42, y=70, tab=1, epoch=epoch)
    send("type", text="report-verified", tab=1, epoch=epoch)
    assert send("frame")["png"] != first["png"]
    new_epoch = send("take")["epoch"]
    send("return", expected=409, epoch=epoch)
    send("return", epoch=new_epoch)
    send("key", expected=409, key="Tab", tab=1, epoch=new_epoch)
    assert not send("frame")["manual"]
    assert json.loads(browser("inspect")["content"][0]["text"])["page"]["activeElement"] == "INPUT"
    # Restore the initial focus before the rest of the existing MCP smoke.
    assert not browser("press_key", key="Shift+Tab")["isError"]


    chromium = os.environ.get("AC_VIEWER_TEST_CHROMIUM")
    if chromium:
        from playwright.sync_api import expect, sync_playwright
        with sync_playwright() as playwright:
            # This Chromium renders the host-side UI; the guest below remains a fixture.
            client = playwright.chromium.launch(executable_path=chromium)
            try:
                for width, height in ((1280, 840), (390, 844)):
                    page = client.new_page(viewport={"width": width, "height": height})
                    page.goto(origin)
                    expect(page.get_by_role("heading", name="Browser")).to_be_visible()
                    page.get_by_label("Viewer access key").fill(key)
                    page.get_by_role("button", name="Connect").click()
                    expect(page.locator("#mode")).to_have_text("Watching")
                    img = page.get_by_role("img", name="Live view of the active Chromium tab")
                    expect(img).to_be_visible()
                    page.wait_for_function("document.querySelector('#screen').naturalWidth === 1024")
                    assert page.evaluate("document.documentElement.scrollWidth === innerWidth")
                    page.get_by_role("button", name="Take control").click()
                    expect(page.locator("#mode")).to_have_text("You’re in control")
                    assert browser("screenshot")["isError"]
                    rendered = img.get_attribute("src")
                    box = img.bounding_box()
                    assert box
                    img.click(position={"x": 42.5 * box["width"] / 1024,
                                        "y": 70.5 * box["height"] / 768})
                    expect(page.locator("#viewer")).to_have_attribute("aria-busy", "false")
                    page.get_by_label("Text to type into the page").fill(
                        "local fixture input" if width == 1280 else "report-verified")
                    page.get_by_role("button", name="Type", exact=True).click()
                    expect(img).not_to_have_attribute("src", rendered)
                    page.get_by_role("button", name="Return to agent").click()
                    expect(page.locator("#mode")).to_have_text("Watching")
                    assert not browser("screenshot")["isError"]
                    assert not browser("press_key", key="Shift+Tab")["isError"]
                    page.close()
            finally:
                client.close()


binary = str(Path(sys.argv[1]).resolve())
runtime = sys.argv[3] if len(sys.argv) > 3 else "podman"
if len(sys.argv) >= 3:
    workspace = sys.argv[2]
    session(binary, workspace, os.environ.copy())
    session(binary, workspace, os.environ.copy(), allow_exec=True)
    session(binary, workspace, os.environ.copy(), artifact="report.txt", expected="report:v1\n")
    session(binary, workspace, os.environ.copy(), artifact="report.txt", expected="report:v1\n")
    session(binary, workspace, os.environ.copy(), artifact="private.txt")
    print("Verified Artifact read after MCP reconnect and workspace recreation.\nVerified MCP stdio against a local rootless container runtime.")
else:
    with tempfile.TemporaryDirectory() as root:
        p = Path(root) / "podman"
        p.write_text(
            '#!/bin/sh\n'
            '[ "$1" = --remote=false ] || exit 41\nshift\n'
            'if [ "$1" = exec ] && [ "$2" = -i ] && [ "${13}" = artifact-import ]; then shift 11; exec python3 "$AC_ARTIFACT_FIXTURE" "$@"; fi\n'
            'if [ "$1" = exec ] && [ "$2" = -i ]; then shift 2; exec python3 "$AC_FAKE_CHROMIUM" "$@"; fi\n'
            'if [ "$1" = exec ] && [ "${12}" = artifact-read ]; then shift 10; exec python3 "$AC_ARTIFACT_FIXTURE" "$@"; fi\n'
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
        guest = Path(root) / "guest"
        guest.mkdir()
        (guest / "report.txt").write_bytes("report:v1\nnaïve\n".encode())
        (guest / "bad.txt").write_bytes(b"\xff")
        binary_artifact = (bytes(range(256)) * 8192)
        (guest / "binary.dat").write_bytes(binary_artifact)
        (guest / "oversized.dat").write_bytes(binary_artifact + b"x")
        (guest / "large.txt").write_bytes(b"." * 32769)
        (guest / "at-limit.txt").write_bytes(b"." * 32768)
        (Path(root) / "outside.txt").write_text("do not read")
        (guest / "link.txt").symlink_to(Path(root) / "outside.txt")
        (guest / "nested").mkdir()
        os.mkfifo(guest / "pipe.txt")
        env |= {"AC_ARTIFACT_FIXTURE": str(Path(__file__).with_name("artifact-fixture.py").resolve()),
                "AC_FIXTURE_WORKSPACE": str(guest)}
        session(binary, "example", env)
        for _ in range(2):
            session(binary, "example", env, artifact="report.txt", expected="report:v1\nnaïve\n")
        for rejected in ["private.txt", "bad.txt", "large.txt", "link.txt", "nested", "pipe.txt"]:
            session(binary, "example", env, artifact=rejected)
        session(binary, "example", env, artifact="at-limit.txt", expected="." * 32768)
        command = [binary, "artifact", "read", "example", "report.txt"]
        read = subprocess.run(command, env=env, check=True, stdout=subprocess.PIPE)
        assert read.stdout == (guest / "report.txt").read_bytes()
        def export(name):
            return subprocess.run([binary, "artifact", "export", "example", name],
                                  env=env, capture_output=True)

        exact = export("binary.dat")
        assert exact.returncode == 0 and exact.stdout == binary_artifact, exact.stderr
        assert export("bad.txt").stdout == b"\xff"
        for name in ("oversized.dat", "absent.dat", "nested", "link.txt", "pipe.txt",
                     "../outside.txt"):
            failed = export(name)
            assert failed.returncode and not failed.stdout, name
        assert b"2 MiB export" in export("oversized.dat").stderr
        refused = subprocess.run(command[:-1] + ["binary.dat"], env=env, capture_output=True)
        assert refused.returncode and not refused.stdout
        master, slave = os.openpty()
        try:
            refused = subprocess.run([binary, "artifact", "export", "example", "binary.dat"],
                                     stdout=slave, stderr=subprocess.PIPE, env=env)
            assert refused.returncode and b"terminal output is refused" in refused.stderr
        finally:
            os.close(slave)
            os.close(master)
        session(binary, "example", env, artifact="binary.dat")
        def imported(name, data, *, fault=False, raw=False):
            args = [binary, "artifact", "import", "example", name]
            if raw:
                args += ["--binary"]
            return subprocess.run(args,
                                  env=env | ({"AC_FIXTURE_SHORT_INPUT": "1"} if fault else {}),
                                  input=data, capture_output=True)

        full = imported("import.dat", binary_artifact, raw=True)
        assert full.returncode == 0 and export("import.dat").stdout == binary_artifact, full.stderr
        assert imported("import.dat", b"new content", raw=True).returncode
        assert export("import.dat").stdout == binary_artifact
        oversized = imported("binary-large.dat", binary_artifact + b"x", raw=True)
        assert oversized.returncode and b"2 MiB binary" in oversized.stderr
        assert imported("binary-short.dat", binary_artifact, raw=True, fault=True).returncode
        assert imported("binary-not-opted-in.dat", b"\xff").returncode
        assert imported("bad/target.dat", b"\xff", raw=True).returncode
        for name in ("binary-large.dat", "binary-short.dat", "binary-not-opted-in.dat"):
            assert not (guest / name).exists()
        assert imported("binary-empty.dat", b"", raw=True).returncode == 0
        assert export("binary-empty.dat").returncode == 0
        assert export("binary-empty.dat").stdout == b""
        data = "item,total\npiñata,42\n".encode()
        assert imported("input.csv", data).returncode == 0
        assert (guest / "input.csv").read_bytes() == data
        assert imported("input.csv", b"different").returncode != 0
        assert (guest / "input.csv").read_bytes() == data
        for name in ["link.txt", "nested", "../outside.txt", "pipe.txt"]:
            r = imported(name, b"overwrite")
            assert r.returncode and not r.stdout
        assert (Path(root) / "outside.txt").read_text() == "do not read"
        assert not list((guest / "nested").iterdir())
        assert imported("too-big.txt", b"a" * 32769).returncode
        assert imported("bad-input.txt", b"\xff").returncode
        assert imported("interrupted.txt", data, fault=True).returncode
        assert not (guest / "interrupted.txt").exists()
        assert not (guest / "too-big.txt").exists() and not (guest / "bad-input.txt").exists()
        assert imported("limit.txt", b"a" * 32768).returncode == 0
        assert (guest / "limit.txt").read_bytes() == b"a" * 32768
        assert imported("empty.txt", b"").returncode == 0
        assert (guest / "empty.txt").read_bytes() == b""
        empty = export("empty.txt")
        assert empty.returncode == 0 and empty.stdout == b""
        from concurrent.futures import ThreadPoolExecutor
        with ThreadPoolExecutor(max_workers=2) as pool:
            races = list(pool.map(lambda d: imported("race.txt", d).returncode, [b"one", b"two"]))
        assert sum(code == 0 for code in races) == 1
        assert (guest / "race.txt").read_bytes() == (b"one" if races[0] == 0 else b"two")
        assert not list(guest.glob(".agent-computer-import.*"))
        invalid = subprocess.run(command[:-1] + ["../outside.txt"], env=env, capture_output=True)
        assert invalid.returncode and not invalid.stdout
        session(binary, "example", env, allow_exec=True)
        session(binary, "example", env, allow_browser=True)
        try:
            with socket.socket() as probe:
                probe.bind(("127.0.0.1", 0))
        except PermissionError:
            if os.environ.get("AC_REQUIRE_WEB_SMOKE") == "1":
                raise
            print("Skipped Browser web smoke: local socket access is unavailable.")
        else:
            session(binary, "example", env, allow_browser=True, viewer_key=Path(root) / "viewer.key")
            print("Verified owner-only web viewing, takeover and handback on the MCP browser fixture.")
        sdk = os.environ.get("AC_MCP_SDK_PYTHON")
        if sdk:
            sdk_check = [sdk, str(Path(__file__).with_name("mcp-sdk-smoke.py").resolve()),
                         binary, "example"]
            subprocess.run(sdk_check, env=env, check=True, timeout=60)
            subprocess.run(sdk_check + ["--browser"], env=env, check=True, timeout=60)
            receipts = Path(root) / "receipts"
            receipts.mkdir(mode=0o700)
            subprocess.run([binary, "job", "run", receipts, "example", "build-report",
                            "--", "/bin/echo", "mcp-ok"], env=env, check=True, timeout=10)
            receipt_args = ["--receipt-dir", str(receipts), "--job-id", "build-report"]
            for _ in range(2):
                subprocess.run(sdk_check + receipt_args +
                               ["--expect-report", str(guest / "report.txt")],
                               env=env, check=True, timeout=60)
            wrong = subprocess.run(sdk_check + receipt_args[:-1] +
                                   ["never-ran", "--expect-report", str(guest / "report.txt")],
                                   env=env, capture_output=True, timeout=60)
            assert wrong.returncode == 1 and b"unexpected receipt" in wrong.stderr, wrong
            (guest / "report.txt").unlink()
            subprocess.run(sdk_check + receipt_args[:-1] + ["never-ran", "--report-absent"],
                           env=env, check=True, timeout=60)
        print("Verified MCP stdio routing and opt-in with a Podman test double, not a real container.")
