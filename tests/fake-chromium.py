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


PNG = (
    b"\x89PNG\r\n\x1a\n"
    + png_chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0))
    + png_chunk(b"IDAT", zlib.compress(b"\0\0\0\0"))
    + png_chunk(b"IEND", b"")
)
url = "about:blank"
focused = False
entered = ""
while True:
    b = bytearray()
    while (byte := sys.stdin.buffer.read(1)) != b"\0":
        if not byte:
            sys.exit()
        b.extend(byte)
    request = json.loads(b)
    method, params = request["method"], request["params"]
    if method not in ("Target.createTarget", "Target.attachToTarget", "Browser.close"):
        assert request["sessionId"] == "attached-tab"
    result = {}
    if method == "Target.createTarget":
        result = {"targetId": "local-tab"}
    elif method == "Target.attachToTarget":
        assert params == {"targetId": "local-tab", "flatten": True}
        result = {"sessionId": "attached-tab"}
    elif method == "Emulation.setDeviceMetricsOverride":
        assert params == {"width": 1024, "height": 768, "deviceScaleFactor": 1, "mobile": False}
    elif method == "Page.navigate":
        url = params["url"]
        assert url in ("file:///workspace/report.html", "file:///workspace/next.html")
        result = {"frameId": "fixture"}
    elif method == "Runtime.evaluate":
        assert params["returnByValue"] is True
        if params["expression"] == "({url:location.href,state:document.readyState})":
            result = {"result": {"value": {"url": url, "state": "complete"}}}
        else:
            assert params["expression"].startswith("({title:document.title.slice")
            result = {"result": {"value": {"url": url, "title": "Fixture", "activeElement": "INPUT" if focused else "BODY"}}}
    elif method == "Accessibility.getFullAXTree":
        assert params == {"depth": 4}
        result = {"nodes": [{"ignored": False, "role": {"value": "textbox"}, "name": {"value": "Report form"}, "value": {"value": entered}}]}
    elif method == "Input.dispatchMouseEvent":
        if params["type"] == "mouseWheel":
            assert params["deltaY"] == 400
        else:
            assert (params["x"], params["y"]) == (42, 70)
            focused = params["type"] == "mouseReleased"
    elif method == "Input.insertText":
        assert focused and params["text"] == "local fixture input"
        entered = params["text"]
    elif method == "Page.captureScreenshot":
        assert params == {"format": "png", "captureBeyondViewport": False}
        result = {"data": base64.b64encode(PNG).decode()}
    elif method != "Browser.close":
        raise AssertionError(method)
    # Unsolicited events must never be mistaken for the response.
    event = {"method": "Page.fixtureEvent", "params": {}}
    for message in [event, {"id": request["id"], "result": result}]:
        sys.stdout.buffer.write(json.dumps(message).encode() + b"\0")
    sys.stdout.buffer.flush()
    if method == "Browser.close":
        sys.exit()
