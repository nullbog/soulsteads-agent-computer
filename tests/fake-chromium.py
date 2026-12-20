"""Deterministic Chrome DevTools pipe fixture, not a browser implementation."""
import base64
import json
import struct
import sys
import zlib

assert sys.argv[1:7] == [
    "--user=1000:1000", "--workdir=/workspace", "soulsteads-ac-example",
    "/bin/sh", "-c", 'exec "$@" 3<&0 4>&1 1>&2',
]
assert sys.argv[7:14] == [
    "agent-computer-browser", "/usr/bin/chromium", "--headless", "--no-first-run",
    "--remote-debugging-pipe", "--user-data-dir=/workspace/.agent-computer-browser/test", "about:blank",
]
assert not any("--no-sandbox" in arg or "remote-debugging-port" in arg for arg in sys.argv)


def png_chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))


def fixture_png(color):
    row = b"\0" + bytes(color) * 1024
    return (
        b"\x89PNG\r\n\x1a\n"
        + png_chunk(b"IHDR", struct.pack(">IIBBBBB", 1024, 768, 8, 2, 0, 0, 0))
        + png_chunk(b"IDAT", zlib.compress(row * 768))
        + png_chunk(b"IEND", b"")
    )


tabs = {}
next_tab = 1
closing = None
active = None
key_down = None
browser_methods = ("Target.createTarget", "Target.attachToTarget", "Target.activateTarget",
                   "Target.closeTarget", "Target.getTargets", "Browser.close")
while True:
    b = bytearray()
    while (byte := sys.stdin.buffer.read(1)) != b"\0":
        if not byte:
            sys.exit()
        b.extend(byte)
    request = json.loads(b)
    method, params = request["method"], request["params"]
    if method not in browser_methods:
        assert request["sessionId"] == f"attached-{active}"
        tab = tabs[active]
    else:
        assert "sessionId" not in request
    result = {}
    if method == "Target.createTarget":
        target = f"local-{next_tab}"
        tabs[next_tab] = {"url": "about:blank", "focused": False, "entered": ""}
        next_tab += 1
        result = {"targetId": target}
    elif method == "Target.attachToTarget":
        target = int(params["targetId"].split("-")[-1])
        assert target in tabs and params["flatten"] is True
        result = {"sessionId": f"attached-{target}"}
    elif method == "Target.activateTarget":
        active = int(params["targetId"].split("-")[-1])
        assert active in tabs
    elif method == "Target.closeTarget":
        target = int(params["targetId"].split("-")[-1])
        assert target in tabs and closing is None
        closing = target
        result = {"success": True}
    elif method == "Target.getTargets":
        result = {"targetInfos": [{"targetId": f"local-{key}"} for key in tabs]}
        if closing is not None:
            del tabs[closing]
            closing = None
    elif method == "Emulation.setDeviceMetricsOverride":
        assert params == {"width": 1024, "height": 768, "deviceScaleFactor": 1, "mobile": False}
    elif method == "Page.navigate":
        tab["url"] = params["url"]
        assert tab["url"] in ("file:///workspace/report.html", "file:///workspace/next.html",
                              "file:///workspace/missing.html")
        result = ({"errorText": "ERR_FILE_NOT_FOUND"} if tab["url"].endswith("/missing.html")
                  else {"frameId": "fixture"})
    elif method == "Runtime.evaluate":
        assert params["returnByValue"] is True
        if params["expression"] == "({url:location.href,state:document.readyState})":
            result = {"result": {"value": {"url": tab["url"], "state": "complete"}}}
        else:
            assert params["expression"].startswith("({title:document.title.slice")
            result = {"result": {"value": {"url": tab["url"], "title": "Fixture", "activeElement": "INPUT" if tab["focused"] else "BODY"}}}
    elif method == "Accessibility.getFullAXTree":
        assert params == {"depth": 4}
        result = {"nodes": [{"ignored": False, "role": {"value": "textbox"}, "name": {"value": "Report form"}, "value": {"value": tab["entered"]}}]}
    elif method == "Input.dispatchMouseEvent":
        if params["type"] == "mouseWheel":
            assert params["deltaY"] == 400
        else:
            assert abs(params["x"] - 42) <= 3 and abs(params["y"] - 70) <= 3
            tab["focused"] = params["type"] == "mouseReleased"
    elif method == "Input.dispatchKeyEvent":
        expected = ({"key": "Tab", "code": "Tab", "modifiers": 0,
                     "windowsVirtualKeyCode": 9} if active == 2 else
                    {"key": "Tab", "code": "Tab", "modifiers": 8,
                     "windowsVirtualKeyCode": 9})
        if key_down is None:
            assert params == dict(expected, type="rawKeyDown")
            key_down = active
        else:
            assert active == key_down
            assert params == dict(expected, type="keyUp")
            key_down = None
            tab["focused"] = params["modifiers"] == 0
    elif method == "Input.insertText":
        assert tab["focused"] and params["text"] in ("local fixture input", "report-verified")
        tab["entered"] = params["text"]
    elif method == "Page.captureScreenshot":
        assert params == {"format": "png", "captureBeyondViewport": False}
        # Transport fixture only. Real Chromium independently renders these states.
        color = ((56, 94, 172) if tab["url"].endswith("/next.html") else
                 (33, 134, 90) if tab["entered"] == "report-verified" else (185, 75, 52))
        result = {"data": base64.b64encode(fixture_png(color)).decode()}
    elif method != "Browser.close":
        raise AssertionError(method)
    # Unsolicited events must never be mistaken for the response.
    event = {"method": "Page.fixtureEvent", "params": {}}
    for message in [event, {"id": request["id"], "result": result}]:
        sys.stdout.buffer.write(json.dumps(message).encode() + b"\0")
    sys.stdout.buffer.flush()
    if method == "Browser.close":
        assert key_down is None
        sys.exit()
