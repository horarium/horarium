# Changelog

All notable user-visible changes to Horarium are recorded here. The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). [CONTRIBUTING.md](CONTRIBUTING.md#changelog) says which changes need an entry.

## [Unreleased]

### Added

- Conversations in ChatGPT (chatgpt.com and chat.openai.com) and Claude (claude.ai) are recognized in the browser: one conversation is one entity, keyed by the conversation id from the address, so a title that changes does not split it. Project pages, ChatGPT custom GPT pages and Claude projects yield no entity; settings, login, the start page and shared links name nothing. The Claude desktop app is not covered: its window title is the application name only. The address formats are assumed from the sites as seen in a browser and have not been checked with Horarium on a Mac.
- Documents of Microsoft Word, Excel and PowerPoint, and of Pages, Numbers and Keynote, are recognized: the document name comes from the window title, without the file extension and without markers such as `[Compatibility Mode]`, `(Read-Only)`, `- Saved to my Mac` or `— Edited`, so one document stays one entity while it is edited. The start screens and template choosers name no document. These apps now have the category `documents`. The title markers are English only, and the formats are assumed from public documentation: they have not been seen on a Mac yet.
- Pages of GitLab (gitlab.com), Linear and Google Docs are recognized. For GitLab the project, with nested groups, and the merge request or issue number, from addresses that contain `/-/` (a bare `/group/project` address is not read, because it cannot be told from a subgroup); for Linear the workspace and the issue key, project or team; for Google Docs, Sheets and Slides the kind and the document id. The query string of these addresses is still dropped entirely, and published copies and Google Forms are not recognized. Jira is not covered yet: it needs host wildcards. Self-hosted GitLab is not covered either.
- The Today window says when the list may be out of date. If a later read fails, the last list stays on screen and a note under it gives the reason. The next successful read removes the note.
- Window titles of Chrome (also Beta and Canary), Chromium, Brave, Edge and Arc are recognized: the browser name and, in Chrome, Chromium and Brave, the browser profile name are dropped from the title, leaving the page title. Only Chrome's title format has been seen on a Mac; the others are assumed to follow it, and Arc, which shows the page title alone, loses nothing. These windows now have the category `browser`.
- A browser can be opted in to record its titles and addresses where Horarium cannot tell whether a window is private (Safari, Firefox, and a Chromium browser whose Automation you declined), one browser at a time. The choice is a new file, `browsers.json`, next to the database (mode 600), and nothing is opted in without it. There is no screen for it yet; it comes with the permissions screen. A change made through the app applies from the next sample; a hand edit of the file applies the next time the app starts. Private windows of an opted-in browser are recorded too. See [ADR-0021](docs/adr/0021-browser-opt-in.md).
- Cursor windows are recognized: the file and workspace come from the title, as in VS Code. Cursor shares its bundle id with other ToDesktop apps such as Grok Build, so a catalog profile can now also require the application name with `app_names`, and a profile for a ToDesktop bundle id must. Profiles that use `app_names` are rejected by an older Horarium. Cursor's title format is assumed to be VS Code's until checked on a Mac.
- Telegram, Slack and WhatsApp window titles are recognized. An unread count in the title is ignored, so one conversation stays one conversation as the count changes. A Telegram window with no chat open stays one conversation as well.
- A catalog profile can set `entity.fallback`: the entity used when a title matched but the template's fields were not in it. Profiles that set it are rejected by an older Horarium.
- The `horarium` command line tool: `horarium status` says whether Horarium is recording and what is in front, `horarium today` lists today's active time by application and window title (`--json` for scripts), and `horarium doctor` checks the database, its permissions and the app's status. It only reads the database.
- Clicking the menu bar icon opens a window with today's total and what it was spent on, by application and window title. It reads again every minute while it is open. It shows "Nothing recorded yet today" before there is anything.
- The menu bar app records the day into `horarium.db` under `~/Library/Application Support/Horarium` and shows today's active total in its menu.
- On macOS the collector reads the address of the active tab in Chromium-family browsers through Apple Events, which macOS asks you to allow for each browser (Automation). Nothing of an incognito window is recorded. Safari and Firefox, and a Chromium browser whose Automation you declined, are recorded as the application only, because their private windows cannot be detected yet.
- `horarium mcp` serves your recorded time to an AI client (Claude Code, Cursor and others) over MCP, on standard input and output. It has five read-only tools: `overview`, `timeline_get`, `activities_query`, `stats_total` and `stats_top`. It works with the app closed, opens no network port, and writes each call that reaches a tool to `<database>.agent-audit.jsonl` next to the database. There is no approval step yet: any client you configure to run it can read all recorded history. See [docs/mcp.md](docs/mcp.md).
- A Terminal window is the directory or host in its title. The window size is ignored, so resizing keeps the same place.
- `scripts/install-macos.sh` builds Horarium.app for your own Mac, signs it with a local certificate so that the Accessibility and Automation grants survive rebuilds, installs it and starts it at login; `--uninstall` removes it. See the README.

### Changed

- `horarium status` says `recording, but no input for N s` when Horarium is running but no snapshot or heartbeat has arrived for longer than the collector's 5 second report limit, plus a one second margin. It reads this from the open span in the database, so it does not see a collector that stops while a withheld application or window is in front, because those heartbeats are not stored.
- A system clock that was once set far ahead no longer pins later recording to its future. When the clock is corrected, Horarium starts a new timeline at the right time, and where records from the wrong clock and the right one cover the same time, the later timeline counts. The database schema is now version 2: Horarium migrates it on start and keeps a backup next to it, and an older command line tool reports the schema as newer than it supports.
- The menu bar app now records the window title and address of a normal window in Chromium-family browsers once you allow Automation for that browser, and still nothing of an incognito window. Where a browser cannot tell a private window, only the application is recorded, as before. The status file the app writes, which `horarium doctor` reads, now lists the Automation state of each browser.
- The database now always has its `-wal` and `-shm` files next to it, also after Horarium quits. Copy or back up all three files together: the command line tool refuses a database without them and asks to start the app once.

### Fixed

- `scripts/install-macos.sh` accepts an Apple Silicon Mac even when it is run from a Rosetta shell.
- Time spent in Horarium itself is left empty. A Horarium window in front is no longer stored as the application `horarium-desktop`.
- `horarium doctor` says a database with a negative schema version is damaged, instead of newer than this version of Horarium. It also reports a `-wal` or `-shm` file next to the database when someone other than the owner can read it.

<!-- Entries go above this comment. Link references stay at the end of the file. -->

[Unreleased]: https://github.com/horarium/horarium/commits/main
