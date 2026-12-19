#!/usr/bin/env python3
"""Optional interoperability check. Install the official Python SDK separately."""
import asyncio
import json
import os
from pathlib import Path
import sys

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client


async def main():
    binary = str(Path(sys.argv[1]).resolve())
    workspace = sys.argv[2]
    for enabled in (False, True):
        args = ["mcp", workspace] + (["--allow-exec"] if enabled else [])
        config = StdioServerParameters(command=binary, args=args, env=dict(os.environ))
        async with stdio_client(config) as (recv, send):
            async with ClientSession(recv, send) as session:
                hello = await session.initialize()
                assert hello.serverInfo.name == "agent-computer"
                actual = [t.name for t in (await session.list_tools()).tools]
                assert actual == (["computer_status", "guest_run"] if enabled else ["computer_status"])
                status = await session.call_tool("computer_status")
                assert not status.isError
                assert json.loads(status.content[0].text)["workspace"] == workspace
                if enabled:
                    result = await session.call_tool("guest_run", {"argv": ["/bin/echo", "mcp-ok"]})
                    assert not result.isError, result
                    assert json.loads(result.content[0].text)["stdout"] == "mcp-ok\n"
    print("Verified official MCP client interoperability.")


asyncio.run(main())
