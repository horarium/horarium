# ADR-0015: The Stage 1 CLI reads the database and a status file

- Status: Proposed
- Date: 2026-12-11

## Context

[Architecture §3](../architecture.md#processes) has the CLI talk to the app over a local socket. That socket, and the approval of its clients, is Stage 3 work ([§10](../architecture.md#mcp), ADR-0006). `status`, `today` and `doctor` are needed in Stage 1 ([issue #66](https://github.com/horarium/horarium/issues/66)), and `doctor` matters most when the app is not running.

A read-only SQLite connection to a database in WAL mode creates the `-wal` and `-shm` files if they are not there, and the last connection of a writer normally removes them. So a plain read-only open writes next to the database exactly when the app is closed.

## Decision

**The CLI reads, and does not connect to the app.** It reads the database through `commands`, with `SQLITE_OPEN_READ_ONLY` and `query_only`, in one transaction, and closes before it prints. It takes no lock of the store, runs no migration, releases no tail, runs no checkpoint and never opens with `immutable=1`. It reads one schema version, its own; migrating is the app's job.

**A read creates no file.** The store sets SQLite's persistent WAL, with `journal_size_limit = 0`, so its log files stay after the last close and the log is emptied. If either file is missing from a database in WAL mode (a copy, a restore), the reader refuses and says to start the app once.

**The app says how it is in a status file**, `<database>.status.json`: format version, time of writing, process id, app version, recording or paused, Accessibility, and Automation per browser with the time it was last checked. Version 2 adds the browsers opted in to record private windows ([ADR-0021](0021-browser-opt-in.md)). The format is internal to Horarium and holds no window text. The app replaces it in one step (a temporary file and a rename), mode 0600, at every change and at least every 10 seconds. A file written more than 30 seconds before or after the reader's clock is stale: the app counts as not running.

The CLI never asks macOS about a permission: TCC permissions belong to a process, so only the app knows its own.

## Consequences

- `doctor` and `today` work with the app closed.
- No new access: a process of the same account can already read the owner-only database ([§11](../architecture.md#11-security-and-privacy)).
- A database now has two more files next to it at all times, `-wal` (empty after a close) and `-shm`.
- A reader holds up a range deletion while it reads; the deletion reports `Busy` after a wait and is repeated. Reads stay short.
- `current` in `status` is the latest checkpointed span, so right after a change it is still the previous window. The recorder's own `status` has no such delay.
- `today --json` is the `today` command's result as it is, with no promise of stability before 1.0. Its texts go through the same cleaning as the terminal output (control characters and the characters that reorder a line removed), because JSON output is often piped back into a terminal (`jq -r`); a consumer gets the cleaned text, not the raw title.
- In Stage 3 the CLI moves to the socket. The reader stays only if `doctor` still needs it without the app.

## Alternatives considered

- **The socket now.** Rejected: it shows nothing when the app is not running, and serving reads without approval would settle ADR-0006 early and break "without approval, a client gets nothing".
- **Let SQLite create the log files.** Rejected: a diagnostic then changes what it examines.
- **`immutable=1`, or a copy of the database in memory.** Rejected: both skip the log, so they can show deleted rows after a crash, and they race with the app starting.
- **Ask macOS from the CLI.** Rejected: the answer would be about the CLI.
