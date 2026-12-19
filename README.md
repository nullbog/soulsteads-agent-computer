# Soulsteads Agent Computer

Give each agent its own computer. It can pick up where it left off, and you can open the same desktop to see what it did.

Agent Computer is planned as a standalone, self-hosted workspace built in Rust. Start with a rootless Linux container per agent, a workspace that survives restarts, and a small set of MCP tools. An optional skill teaches agents how to use those tools or the CLI. No Soulsteads harness or other companion service is required.

**Status:** Planning. The workspace runtime, MCP server, skill, and desktop are not implemented yet.

The planned install paths are Homebrew and one root-level `install.sh`. Neither is available yet.

See the [roadmap](ROADMAP.md) for what to build first and how to tell when it works.
