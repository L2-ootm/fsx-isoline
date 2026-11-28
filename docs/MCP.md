# MCP server

`fsx mcp` runs a Model Context Protocol server on stdio: newline-delimited JSON-RPC 2.0, methods `initialize`,
`ping`, `tools/list` and `tools/call`. Only JSON-RPC goes to stdout; scan and hash progress goes to stderr.
The protocol version requested by the client is echoed back (default `2025-06-18`). Source: [`src/mcp.rs`](../src/mcp.rs).

## Register it

The server is the `fsx` binary with the argument `mcp`. If `fsx` is not on the `PATH` the client sees, use the full
path (`C:\\tools\\fsx.exe` in JSON on Windows).

| Client | How |
|---|---|
| Claude Code | `claude mcp add fsx --scope user -- fsx mcp` |
| Claude Desktop | `claude_desktop_config.json` (Settings > Developer > Edit Config), `mcpServers` block below |
| Cursor | `~/.cursor/mcp.json` or `.cursor/mcp.json` in a project, `mcpServers` block below |
| Windsurf | `~/.codeium/windsurf/mcp_config.json`, `mcpServers` block below |
| VS Code (Copilot agent mode) | `.vscode/mcp.json`: `{"servers": {"fsx": {"type": "stdio", "command": "fsx", "args": ["mcp"]}}}` |
| Any other stdio client | command `fsx`, args `["mcp"]` |

```json
{
  "mcpServers": {
    "fsx": { "command": "fsx", "args": ["mcp"] }
  }
}
```

Environment variables (`FSX_HOME`, `FSX_VAULT`, `FSX_DENY`, see [CONFIGURATION.md](CONFIGURATION.md)) can be passed
with the client's `env` field.

Check it by hand:

```sh
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' | fsx mcp
```

## Tools

| Tool | Arguments | Returns |
|---|---|---|
| `fsx_scan` | `root`, `mode` (`adaptive` \| `exact` \| `fast`) | files, dirs, size, `cut_dirs`, timings |
| `fsx_du` | `path`, `depth` (1), `top` (15) | biggest subfolders with files and size |
| `fsx_find` | `under`, `name`, `ext`, `min_size`, `max_size`, `newer`, `older`, `sort`, `limit` (50) | matching files, `matched`, `more` |
| `fsx_since` | `when` (`7d`, `12h`, `30m`, `2026-10-01 14:00`), `under`, `limit` | files changed after `when`, newest first |
| `fsx_dups` | `under`, `min_size` (`1MB`), `top` (20) | duplicate groups, `reclaimable` |
| `fsx_status` | none | indexed roots with age, size, completeness |
| `fsx_mem_recall` | `query`, `budget`, `limit`, `type`, `include_superseded` | note ids, titles, one-line summaries within the token budget |
| `fsx_mem_get` | `ids`, `max_tokens` | full note text and links |
| `fsx_mem_add` | `type`, `title`, `summary`, `body`, `tags`, `entities`, `aliases`, `links`, `source`, `valid_from`, `grade` | new note id |

Every answer is compact JSON. Lists stop at `limit` or `top` and report how many more there are (`more`), so an
agent reads hundreds of tokens, not a directory dump.

## What the server tells the agent

The `initialize` reply carries these instructions:

> Persistent file-system index. Answers come from a persistent index, not a live walk: check index_age_s, and if
> partial=true say the totals exclude cut subtrees. If a path is not indexed, call fsx_scan on its folder or drive
> root first (adaptive mode cuts pathologically slow subtrees and reports them). Results hold real paths: do not
> send them to third parties. Memory vault: fsx_mem_recall first (ids, titles, one-line summaries within a token
> budget), then fsx_mem_get only the ids you need. Write durable decisions, lessons, people and open items with
> fsx_mem_add, citing the source line.

## Errors

A tool error returns `isError: true` with the message as text. A panic inside a scan or hash is caught and returned
as an error; the server keeps running.
