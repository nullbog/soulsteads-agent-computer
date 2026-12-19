#!/usr/bin/env python3
"""Check the Agent Computer CLI through the official MCP Python SDK."""
import argparse
import asyncio
import base64
import json
import os
from pathlib import Path

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client


async def check(args, *, allow_exec=False, artifact=False):
    server = ["--runtime", args.runtime, "mcp", args.workspace]
    tools = ["computer_status"]
    if allow_exec:
        server += ["--allow-exec"]
        tools += ["guest_run"]
    if artifact:
        server += ["--read-artifact", "report.txt"]
        tools += ["artifact_read"]
    if args.receipt_dir:
        server += ["--read-job", str(args.receipt_dir.resolve()), args.job_id]
        tools += ["job_status"]
    config = StdioServerParameters(
        command=str(args.binary.resolve()), args=server, env=dict(os.environ)
    )
    async with stdio_client(config) as (recv, send):
        async with ClientSession(recv, send) as session:
            hello = await session.initialize()
            assert hello.serverInfo.name == "agent-computer"
            actual = [t.name for t in (await session.list_tools()).tools]
            assert actual == tools, (actual, tools)
            status = await session.call_tool("computer_status")
            assert not status.isError
            assert json.loads(status.content[0].text)["workspace"] == args.workspace
            if args.receipt_dir:
                receipt = await session.call_tool("job_status")
                assert not receipt.isError, "approved job receipt could not be read"
                expected_receipt = (
                    {"state": "not_reserved"} if args.report_absent
                    else {"state": "runtime_exited", "exit_code": 0}
                )
                assert json.loads(receipt.content[0].text) == expected_receipt, "unexpected receipt"
                for override in ({"workspace": "other"}, {"job_id": "other"},
                                 {"receipt_dir": str(args.receipt_dir.parent)}):
                    denied = await session.call_tool("job_status", override)
                    assert denied.isError, "job receipt grant accepted an override"
                forbidden = await session.call_tool("guest_run", {"argv": ["/bin/true"]})
                assert forbidden.isError, "readback session accepted a guest command"
            if allow_exec:
                result = await session.call_tool("guest_run", {"argv": ["/bin/echo", "mcp-ok"]})
                assert not result.isError
                assert json.loads(result.content[0].text)["stdout"] == "mcp-ok\n"
            if artifact:
                expected = args.expect_report
                actual = await session.call_tool("artifact_read")
                if expected is None:
                    assert actual.isError, "workspace without the report returned content"
                else:
                    assert not actual.isError, "approved report could not be read"
                    payload = json.loads(actual.content[0].text)
                    assert payload["filename"] == "report.txt"
                    assert payload["text"].encode("utf-8") == expected.read_bytes()
                for overrides in ({"filename": "private.txt"}, {"workspace": "other"}):
                    denied = await session.call_tool("artifact_read", overrides)
                    assert denied.isError, "artifact grant accepted an override"


async def browser_check(args):
    from browser_frame import READY, SECOND_TAB, TYPED, assert_browser_frame

    server = ["--runtime", args.runtime, "mcp", args.workspace, "--allow-browser"]
    config = StdioServerParameters(
        command=str(args.binary.resolve()), args=server, env=dict(os.environ)
    )
    async with stdio_client(config) as (recv, send):
        async with ClientSession(recv, send) as session:
            hello = await session.initialize()
            assert hello.serverInfo.name == "agent-computer"
            tools = {t.name for t in (await session.list_tools()).tools}
            assert "browser_press_key" in tools and "guest_run" not in tools

            async def ok(name, **payload):
                result = await session.call_tool(f"browser_{name}", payload)
                assert not result.isError, (name, result)
                return result.content[0]

            async def decoded(name, **payload):
                response = await ok(name, **payload)
                return json.loads(response.text)

            blocked = await session.call_tool("browser_open", {
                "profile": "test", "file": "https://example.invalid",
            })
            assert blocked.isError, "offline browser unexpectedly accepted a remote URL"
            assert (await decoded("open", profile="test", file="report.html"))["active_tab"] == 1
            initial = await decoded("inspect")
            assert initial["page"]["url"] == "file:///workspace/report.html"
            assert initial["page"]["title"] == "Fixture"
            assert {"role": "textbox", "name": "Report form"} in initial["nodes"]
            async def frame(marker):
                image = await ok("screenshot")
                assert image.type == "image" and image.mimeType == "image/png"
                assert_browser_frame(base64.b64decode(image.data, validate=True), marker)

            await frame(READY)

            await ok("click", x=42, y=70)
            await ok("type", text="report-verified")
            focused = await decoded("inspect")
            assert focused["page"]["activeElement"] == "INPUT"
            assert "report-verified" not in json.dumps(focused), "input leaked through inspect"
            await frame(TYPED)
            assert (await decoded("tab_open", file="next.html"))["active_tab"] == 2
            await ok("press_key", key="Tab")
            other = await decoded("inspect")
            assert other["page"]["url"] == "file:///workspace/next.html"
            assert other["page"]["activeElement"] == "INPUT"
            await frame(SECOND_TAB)
            await ok("tab_select", tab=1)
            await frame(TYPED)
            assert (await decoded("inspect"))["page"]["activeElement"] == "INPUT"
            await ok("press_key", key="Shift+Tab")
            assert (await decoded("inspect"))["page"]["activeElement"] != "INPUT"
            await ok("tab_close", tab=2)
            assert (await decoded("tab_list"))["tabs"] == [1]
            await ok("close")
            assert (await session.call_tool("browser_inspect")).isError


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("workspace")
    parser.add_argument("--runtime", choices=("podman", "docker"), default="podman")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--expect-report", type=Path)
    mode.add_argument("--report-absent", action="store_true")
    mode.add_argument("--browser", action="store_true")
    parser.add_argument("--receipt-dir", type=Path)
    parser.add_argument("--job-id")
    args = parser.parse_args()
    if bool(args.receipt_dir) != bool(args.job_id):
        parser.error("--receipt-dir and --job-id must be specified together")
    if args.receipt_dir and (args.expect_report is None and not args.report_absent):
        parser.error("job receipt checks require a report readback mode")
    async with asyncio.timeout(55):
        if args.browser:
            await browser_check(args)
        elif args.expect_report is not None or args.report_absent:
            # Each call starts a fresh CLI process and a fresh read-only MCP session.
            await check(args, artifact=True)
        else:
            for allow_exec in (False, True):
                await check(args, allow_exec=allow_exec)
    print("Official MCP client checks passed.")


if __name__ == "__main__":
    asyncio.run(main())
