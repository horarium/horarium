# ADR-0017: A read-only MCP server over stdio, before Stage 3

- Status: Proposed
- Date: 2026-12-15

## Context

[Architecture §10](../architecture.md#mcp) plans MCP for Stage 3: a bridge that forwards to the app over an owner-only Unix socket, with each client approved in the app and given a level (ADR-0006, still without a file; the registry in [§16](../architecture.md#16-decision-registry) lists it as Proposed). The maintainer decided on 2026-12-15 ([issue #135](https://github.com/horarium/horarium/issues/135)) to bring the read half forward: an agent should be able to answer "what did I do today, or this week" now, and its answers are the benchmark that the local model of Stage 4 is later measured against.

The command layer and the read-only database access of [ADR-0015](0015-cli-reads-the-database.md) already exist, so a server that reads costs little. The socket, the approval screen and the levels do not exist, and they are Stage 3 work. Serving reads before them breaks one sentence of the Stage 3 exit criterion: "without approval, a client gets nothing". This ADR says what replaces it until then.

## Decision

**`horarium mcp` is a read-only MCP server on the standard streams.** The client launches it and speaks to it over stdin and stdout, as MCP clients do for a local server. It opens the database as the CLI does (read-only, per call, no migration, no new file next to the database), so it works with the app closed. It opens no socket and no port. There is no write tool and no suggest tool. It lives in `crates/mcp`, on the official Rust SDK, `rmcp`, with no HTTP transport and without tokio's `net` feature; a test of `dependency-rules` fails if either returns.

**Tools:** `overview`, `timeline_get`, `activities_query`, `stats_total` and `stats_top`, the names of the read group in §10. The reads are in `commands`, which is the only crate that reaches `store` (§12); `mcp` only turns them into tool results.

**Trust, until the socket exists.** There is no approval. The consent is the person's own: they put `horarium mcp` into a client's configuration, or accepted a repository's configuration that does. The server gives a process of the same account nothing new: it could already read the database (owner-only, [§11](../architecture.md#11-security-and-privacy)). It does widen what a client can see compared with the CLI, which shows only today's application and title: history, addresses and document paths. And what a client reads leaves Horarium's control. The documentation says so. A client that Horarium does not trust, for example one started by a repository's `.mcp.json`, is the case that approval would have caught; this ADR does not cover it, and the Stage 3 bridge does. There is no separate switch in the app that turns the server on, and none is added before the Stage 3 bridge (maintainer decision, 2026-12-15, [PR #138](https://github.com/horarium/horarium/pull/138#issuecomment-7729134165)): adding `horarium mcp` to a client's configuration is the person's explicit consent, and a switch would protect against nothing else, because any program running as the same account can already read the database file directly. Window-derived text can still persuade a model that reads it; the documentation keeps that warning.

**The Stage 3 bridge replaces this path.** `horarium mcp` then forwards to the app over the socket, with approval and levels as in §10, and stops reading the database itself. ADR-0006 gets its file then. This ADR does not decide it and does not change §10's description of the end state.

**Window text is data.** Titles, addresses, document paths and application names are untrusted input (I8) and end up in a model's context here:

- Every such string is in an `untrusted` object of a fixed shape, never in a key, a message or a sentence the server builds. Lists are arrays of objects.
- They go through `plain` (control characters, bidirectional controls and line separators, as for the terminal, and also zero-width and other invisible format characters, including the Unicode tag characters that can carry text a person cannot see) and are cut: 200 characters for a title, 500 for an address or a path, with a `truncated` flag.
- Every result starts with a `notice` that says this; so do the server's `instructions` and each tool's description, because a result can reach an agent that never saw them.
- Error messages never repeat window text or the caller's cursor.

JSON string escaping is the boundary of the text; no delimiter or nonce is added, because the server never builds prose from it. This does not stop a title from persuading a model that reads it. With only read tools, such a title can steer an agent that has other tools: the use §10 describes (an agent reads Horarium and writes to Jira or Odoo) puts a web page's `<title>` next to those tools. The server cannot prevent that; it can say that the text is data, and the documentation tells people to keep write-capable tools out of a session that reads Horarium, or to confirm what they do.

**Limits.** A request covers at most 31 local dates and is stated in the user's local dates; results carry a UTC instant and the offset of the zone it was recorded in, never the server's own zone. A page has at most 200 rows and about 48 KiB of JSON, whichever comes first. A cursor is a position by time or rank, tied to the tool, the dates and the filter, and it is not a snapshot: what the app records between two calls can shift the rows after it.

**The audit file.** Every call that reaches a tool, whether it returns a result or is refused there (a bad date, a range that is too long, a bad limit or cursor), appends a line to `<database>.agent-audit.jsonl`: time, the client's own name (cleaned and cut; nobody checks it), tool, the parameters, outcome, and the size and row count of the result. A call that names no tool of the server, or whose arguments do not fit the tool's schema, is refused by the protocol layer before any read and is not logged, so every call that reads the database is logged. Parameters are dates, limits and choices; a free-text filter is logged only as present, and no window text is ever written. The file is created with mode 0600, a link in its place is not followed, and it moves to `.1` at 4 MiB, because no retention step compacts a file. The line is written before the result is handed over, and if it cannot be written the call fails. This is the `agent_audit` log of §7 in the form a read-only process can keep. It is the one file `horarium mcp` creates: ADR-0015's "a read creates no file" holds for the database and the commands without a server. Stage 3 moves the log into the `agent_audit` table, and the file then stops growing.

**Entities.** `activities_query` groups by application and by the host of a page address, which it reports as `site_host`. Entity extraction from the catalog is Stage 2 ([§6](../architecture.md#6-app-and-site-catalog)), and entity keys still have an open point (ADR-0005), so the result does not use the word until the keys are settled.

## Consequences

- An agent can read the day, week and month now, with the app running or not, and the Stage 4 benchmark can start early.
- The Stage 3 exit criterion "without approval, a client gets nothing" holds again only when the bridge lands. Until then the roadmap says the read path exists, and the documentation says what it exposes.
- The result shapes (`untrusted`, `notice`, `next_cursor`, whole seconds) are a public surface from the first release that has them, under the changelog rule. Stage 3 keeps them and adds the suggest and write groups.
- `commands` gains the range reads, the cleaning that the CLI had alone (`printable` moves there; the CLI keeps its own exports) and the audit file.
- The CLI and `mcp` run in different processes with different clocks; the server takes the time at every call, because it lives as long as its client.
- A long-lived reader holds up a range deletion only while a call runs; each call opens and closes the database.

## Alternatives considered

- **Wait for Stage 3.** Rejected by the maintainer: the value is the read side, and it needs none of the machinery of the write side.
- **Write ADR-0006 now.** Rejected: it would settle the socket, the approval and the levels before their stage, which ADR-0015 declined to do. This ADR is narrower and says that it is temporary.
- **A switch in the app that enables the server.** Would restore "without approval, a client gets nothing" in a weaker form. Rejected by the maintainer on 2026-12-15: a same-account process can read the database directly, so the switch protects nothing until the Stage 3 bridge stops the server reading the database itself; it would also need an app setting and a status-file field, which is Stage 3 work.
- **Delimiters or a per-response nonce around window text.** Rejected: JSON is already unambiguous, a nonce breaks recorded results, and both only matter if prose is built from the text, which the server does not do.
- **Hand-written JSON-RPC instead of `rmcp`.** Possible for five tools, but the protocol has versions and lifecycle rules that the SDK tracks. Its license (Apache-2.0) and dependencies pass `cargo deny`; its HTTP side is left off.
- **The audit as a table in the database.** Needs a writer; the server opens the database read-only. Stage 3 does it.
