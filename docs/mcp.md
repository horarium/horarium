# Connecting an AI client to Horarium

`horarium mcp` is a read-only [MCP](https://modelcontextprotocol.io) server on standard input and output. An AI client launches it as a child process; there is no port to open. It reads the same database as `horarium today` ([ADR-0015](adr/0015-cli-reads-the-database.md)), so it works with the app closed. Why it exists, and what it does not do yet, is in [ADR-0017](adr/0017-read-only-mcp-over-stdio.md).

## What it exposes

| Tool | Answers |
|---|---|
| `overview` | Is Horarium recording, is the app running or paused, has the collector gone silent (`silent_for_seconds`), today's active seconds, and the window that was last seen |
| `timeline_get` | The timeline of a range of dates: one row per stretch, with its state and window; in pages |
| `activities_query` | Active time by application and, for pages, by site host; one application with `bundle_id`; in pages |
| `stats_total` | Active seconds of a range and of each date |
| `stats_top` | The applications (`by: app`) or sites (`by: site`) with the most active time |

Dates are your local dates, `YYYY-MM-DD`; a request covers at most 31 days. Lists carry `next_cursor`; pass it back as `cursor`. A cursor is a position, not a snapshot. Durations are whole seconds. A page holds at most 200 rows and about 48 KiB.

## What a client sees

**Everything you recorded in that range**: application names, window titles, page addresses (after the privacy filter of [ADR-0012](adr/0012-privacy-filter.md)) and document paths. Version 1 has no approval step: the client you configure to run `horarium mcp` can read all history, and what it reads goes wherever that client sends it, including to a cloud model. Do not add the server to a client you would not show your screen-time history. Be careful with a repository that ships its own MCP configuration.

Window text is untrusted. It sits under an `untrusted` key, cleaned and cut, and every result starts with a `notice` saying that it is data. A web page's title can still try to talk to a model that reads it. If the same session has tools that write somewhere (a ticket system, a billing tool), keep that session away from Horarium, or confirm what it does.

## The audit file

Every call that reaches a tool is appended to `horarium.db.agent-audit.jsonl` next to the database, readable by you only: time, the client's own name, the tool, the dates and limits asked, the outcome and the size of the result. It holds no window text. It moves to `.1` at 4 MiB and the older `.1` is replaced. If it cannot be written, the call fails. A call with an unknown tool or arguments that do not fit the tool is refused before anything is read and is not logged.

## Where the command is

`scripts/install-macos.sh` installs the tool to `~/.local/bin/horarium` (see the [README](../README.md#run-horarium-on-your-mac-development-build)). Give a client that path in full: a client does not read your shell's `PATH`, so a bare `horarium` may not be found. The examples below write it out: `"$HOME/.local/bin/horarium"` in a shell command, `/Users/<you>/.local/bin/horarium` in JSON, where not every client expands `$HOME`.

## Claude Code

```bash
claude mcp add horarium -- "$HOME/.local/bin/horarium" mcp
```

Or in `.mcp.json`:

```json
{
  "mcpServers": {
    "horarium": { "command": "/Users/<you>/.local/bin/horarium", "args": ["mcp"] }
  }
}
```

## Cursor

In `~/.cursor/mcp.json` (all projects) or `.cursor/mcp.json`:

```json
{
  "mcpServers": {
    "horarium": { "command": "/Users/<you>/.local/bin/horarium", "args": ["mcp"] }
  }
}
```

## Other clients

Any client that starts a local stdio server takes the same command, with the full path from [Where the command is](#where-the-command-is): `/Users/<you>/.local/bin/horarium mcp`, and `--database PATH` before `mcp` to read another database (`/Users/<you>/.local/bin/horarium --database PATH mcp`). The default is `~/Library/Application Support/Horarium/horarium.db`.

## Try it

```bash
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"try","version":"0"}}}' | "$HOME/.local/bin/horarium" mcp
```

prints the server's description. The server stops when the client closes its input.
