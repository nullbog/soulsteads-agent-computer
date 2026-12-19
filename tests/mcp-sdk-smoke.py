#!/usr/bin/env python3
"""Check the Agent Computer CLI through the official MCP Python SDK."""
import argparse
import asyncio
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


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("workspace")
    parser.add_argument("--runtime", choices=("podman", "docker"), default="podman")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--expect-report", type=Path)
    mode.add_argument("--report-absent", action="store_true")
    args = parser.parse_args()
    async with asyncio.timeout(55):
        if args.expect_report is not None or args.report_absent:
            # Each call starts a fresh CLI process and a fresh read-only MCP session.
            await check(args, artifact=True)
        else:
            for allow_exec in (False, True):
                await check(args, allow_exec=allow_exec)
    print("Official MCP client checks passed.")


if __name__ == "__main__":
    asyncio.run(main())
