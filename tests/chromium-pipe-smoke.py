#!/usr/bin/env python3
"""Optional real Chromium protocol smoke: supply an installed Chromium binary.

Run in a disposable network-off namespace. This verifies Chromium's pipe and
methods directly, separately from the full Podman/Docker workspace integration.
"""
import base64
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from browser_frame import READY, SECOND_TAB, TYPED, assert_browser_frame


binary = str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory() as folder:
    folder = Path(folder)
    html = folder / "fixture.html"
    fixtures = Path(__file__).with_name("fixtures")
    html.write_bytes((fixtures / "browser-report.html").read_bytes())
    with subprocess.Popen(
        ["/bin/sh", "-c", 'exec "$@" 3<&0 4>&1 1>&2', "browser-smoke", binary,
         "--headless", "--no-first-run", "--remote-debugging-pipe",
         "--disable-background-networking", f"--user-data-dir={folder / 'profile'}", "about:blank"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
    ) as child:
        sequence = 0
        attached = None

        def call(method, params=None, page=True):
            global sequence
            sequence += 1
            msg = {"id": sequence, "method": method, "params": params or {}}
            if page:
                msg["sessionId"] = attached
            child.stdin.write(json.dumps(msg).encode() + b"\0")
            child.stdin.flush()
            while True:
                frame = bytearray()
                while (byte := child.stdout.read(1)) != b"\0":
                    assert byte, f"Chromium closed while handling {method}"
                    frame.extend(byte)
                    assert len(frame) <= 2 * 1024 * 1024, f"oversized {method} response"
                reply = json.loads(frame)
                if reply.get("id") == sequence:
                    assert "error" not in reply, reply
                    return reply["result"]

        tab = call("Target.createTarget", {"url": "about:blank"}, page=False)["targetId"]
        attached = call("Target.attachToTarget", {"targetId": tab, "flatten": True}, page=False)["sessionId"]
        call("Emulation.setDeviceMetricsOverride", {"width": 1024, "height": 768,
                                                  "deviceScaleFactor": 1, "mobile": False})
        assert "errorText" not in call("Page.navigate", {"url": html.as_uri()})
        for _ in range(30):
            status = call("Runtime.evaluate", {
                "expression": "({title:document.title,url:location.href,state:document.readyState})",
                "returnByValue": True,
            })["result"]["value"]
            if status["url"] == html.as_uri() and status["state"] == "complete":
                break
            time.sleep(0.1)
        else:
            raise AssertionError("fixture did not load")
        assert status["title"] == "Fixture"
        nodes = call("Accessibility.getFullAXTree", {"depth": 4})["nodes"]
        assert any(n.get("name", {}).get("value") == "Report form" for n in nodes)
        def screenshot():
            encoded = call("Page.captureScreenshot", {
                "format": "png", "captureBeyondViewport": False,
            })["data"]
            return base64.b64decode(encoded, validate=True)

        initial_frame = screenshot()
        assert_browser_frame(initial_frame, READY)
        # Positive control: a valid but static screenshot cannot prove typing.
        try:
            assert_browser_frame(initial_frame, TYPED)
        except AssertionError:
            pass
        else:
            raise AssertionError("static screenshot passed the typing assertion")

        for action in ("mousePressed", "mouseReleased"):
            call("Input.dispatchMouseEvent", {"type": action, "x": 42, "y": 70,
                                             "button": "left", "clickCount": 1})
        call("Input.insertText", {"text": "report-verified"})
        value = call("Runtime.evaluate", {
            "expression": "document.activeElement.value", "returnByValue": True,
        })["result"]["value"]
        assert value == "report-verified", value
        def press(key, code, number, modifiers=0, text=None):
            params = {"key": key, "code": code, "windowsVirtualKeyCode": number,
                      "modifiers": modifiers}
            down = dict(params, type="keyDown" if text is not None else "rawKeyDown")
            if text is not None:
                down.update(text=text, unmodifiedText=text)
            call("Input.dispatchKeyEvent", down)
            call("Input.dispatchKeyEvent", dict(params, type="keyUp"))

        def evaluate(expression):
            return call("Runtime.evaluate", {
                "expression": expression, "returnByValue": True,
            })["result"]["value"]

        press("Tab", "Tab", 9)
        assert evaluate("document.activeElement.id") == "check"
        press("Enter", "Enter", 13, text="\r")
        assert evaluate("document.querySelector('#check').textContent") == "Activated"
        press("Tab", "Tab", 9, modifiers=8)
        assert evaluate("document.activeElement.id") == "q"
        press("End", "End", 35)
        press(" ", "Space", 32, text=" ")
        assert evaluate("document.activeElement.value") == "report-verified "
        press("Backspace", "Backspace", 8)
        assert evaluate("document.activeElement.value") == "report-verified"
        call("Input.dispatchMouseEvent", {"type": "mouseWheel", "x": 100, "y": 100,
                                         "deltaX": 0, "deltaY": 100})
        assert_browser_frame(screenshot(), TYPED)
        first_tab, first_session = tab, attached
        second_page = folder / "second.html"
        second_page.write_bytes((fixtures / "browser-next.html").read_bytes())
        second_tab = call("Target.createTarget", {"url": "about:blank"}, page=False)["targetId"]
        assert second_tab != first_tab
        attached = call("Target.attachToTarget", {"targetId": second_tab, "flatten": True},
                        page=False)["sessionId"]
        call("Target.activateTarget", {"targetId": second_tab}, page=False)
        call("Emulation.setDeviceMetricsOverride", {"width": 1024, "height": 768,
                                                  "deviceScaleFactor": 1, "mobile": False})
        assert "errorText" not in call("Page.navigate", {"url": second_page.as_uri()})
        for _ in range(40):
            actual = call("Runtime.evaluate", {"expression": "document.title",
                                                "returnByValue": True})["result"]["value"]
            if actual == "Second tab":
                break
            time.sleep(0.1)
        else:
            raise AssertionError("second tab did not load")
        assert_browser_frame(screenshot(), SECOND_TAB)
        call("Target.activateTarget", {"targetId": first_tab}, page=False)
        attached = first_session
        assert_browser_frame(screenshot(), TYPED)
        same_value = call("Runtime.evaluate", {
            "expression": "document.querySelector('#q').value", "returnByValue": True,
        })["result"]["value"]
        assert same_value == "report-verified", same_value
        assert call("Target.closeTarget", {"targetId": second_tab}, page=False)["success"] is True
        for _ in range(40):
            live_targets = call("Target.getTargets", page=False)["targetInfos"]
            ids = {t["targetId"] for t in live_targets}
            assert first_tab in ids
            if second_tab not in ids:
                break
            time.sleep(0.05)
        else:
            raise AssertionError("second tab was not removed")
        try:
            call("Browser.close", page=False)
        except AssertionError as err:
            if str(err) != "Chromium closed while handling Browser.close":
                raise
        assert child.wait(timeout=5) == 0
print("Real Chromium verified: navigation, accessibility tree, click, typing, keyboard focus and activation, scroll, visible 1024x768 PNG transitions, two isolated managed pages, tab close, and browser close.")
