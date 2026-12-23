# Horarium: implementation plan

Date: 8 December 2026. Status: Accepted baseline. Progress is tracked in GitHub issues and milestones.

Architecture, principles, and terms are in [`architecture.md`](architecture.md). This document covers the order of work, the contents of each stage, and the conditions for moving between stages.

## How the plan works

- A stage ends not on a date but on an **exit criterion**: a verifiable state of the product.
- Each stage produces something usable. After Stage 2, the author can already keep their own time records in Horarium.
- Estimates are rough, in weeks of focused work by one maintainer working with agents. They are recalculated after Stage 0 and are not a commitment.
- Two streams run in parallel with the stages once the foundation exists: extending the catalog and extending the datasets for measuring the model. They are the main supply of small daily tasks.

```mermaid
flowchart LR
  E0["0. Checks"] --> E1["1. Tracker"]
  E1 --> E2["2. Projects and rules"]
  E2 --> E3["3. CLI and MCP"]
  E2 --> E4["4. Local model"]
  E3 --> E4
  E4 --> E5["5. Time entries and meetings"]
  E2 --> E6["6. Catalog breadth"]
  E5 --> E7["7. Release 1.0"]
  E6 --> E7
```

### Running Stage 0 in parallel

Stage 0 checks P1, P3, and the Mac half of P5 need the maintainer's Mac. Checks P2 and P4 need an export from the maintainer's Timing data. They run when that hardware and data are available.

Meanwhile, Linux-only foundation work from Stage 1 may start: the repository skeleton, `model`, `store`, `collector-api` with replay, and the catalog schema. This work holds under every outcome of Stage 0. If the Rust collector fails, only `collector-macos` is replaced by a Swift helper.

### Running Stage 1 in parallel

The exit criterion of Stage 1 needs checks and a week of use on the maintainer's Mac. Meanwhile, since 23 December 2026 (maintainer decision), the Linux-only foundations of Stage 2 may start:

- the project tree types in `model`;
- the rule engine in a new `rules` crate: conditions, decision order, conflicts, explanation;
- entity extraction and grouping in a new `activities` crate.

These are pure crates with no I/O, so they do not touch recording. Until the Stage 1 exit criterion is met they are a parallel stream, like the catalog and the datasets: issues for them are filed now, and implementers take Stage 1 issues first. The catalog stream continues as before. The rest of Stage 2 waits for that criterion: UI, storage migrations, assignment, reports, the Timing import and other Mac-only work outside the catalog.

## Order and its reasons

| Ordering decision | Reason |
|---|---|
| Checks before code | Three assumptions could cancel the architecture; each can be checked in days |
| Rules before the model | The model suggests rules and is verified against labeled history, so both an engine and labels are needed |
| MCP before the model | It is cheap once the command layer exists; it immediately provides analysis by an external agent and a benchmark to compare the local model against. Its read half moved into Stage 1 on 2026-12-15 ([ADR-0017](adr/0017-read-only-mcp-over-stdio.md)) |
| The catalog is a separate stream | It does not block the stages and improves the quality of everything that follows |
| Signing and notarization are deferred from Stage 0 to Stage 7 | The maintainer deferred them from Stage 0 on 2026-12-10: signing is not needed until signed builds for other people exist. The embedded `llama-server` is the risk it leaves open ([ADR-0004](adr/0004-model-in-llama-server.md)) |

## Stage 0. Feasibility checks

**Goal:** confirm or refute the assumptions in §17 of the architecture. Scope: 1–2 weeks. No product code is written; the result is measurements and accepted ADRs.

| # | Check | What we do | Criterion |
|---|---|---|---|
| P1 | Collection | A collector prototype in Rust: title, document, and URL for the maintainer's 30 most common applications | Title for all; URL for Safari, Chrome, Arc, and Firefox; load within target |
| P2 | Model | A week of the maintainer's Timing history with projects; two or three small models; measure the share of time assigned correctly, time to analyze a day, and memory (memory was not measured in the check; it is measured when the default model is chosen, see [the P2 report](stage-0/p2-model.md)) | At least 80% of time correct; analyzing a day takes minutes, not tens of minutes |
| P3 | Stack | An empty Tauri menu bar app. Signing, notarization and the embedded `llama-server` are deferred to Stage 7 (maintainer decision of 2026-12-10, [ADR-0004](adr/0004-model-in-llama-server.md)) | The app runs as a menu bar app; the Stage 7 check is that a signed, notarized build installs and launches on a clean machine with no system warnings |
| P4 | Timing export | The set of fields in the "raw app usage" export | Title, path or URL, duration, and project are present, or a workaround is found |
| P5 | CI | Build and tests on a macOS runner; what part of the collector can be checked without permissions | The boundary of automatic verification is clear |

**Exit:** a report with numbers; ADR-0001…0008 accepted or rewritten, except ADR-0004, which stays Proposed until Stage 7 settles signing and notarization of the embedded executable; the default model chosen.

**If P2 fails:** the product remains a tracker with rules and MCP, and analysis is done by an external agent. Stage 4 is postponed until a suitable model appears. This is a smaller but useful product: the maintainer still gets a free MCP server.

**If P1 fails from Rust:** the collector is written as a Swift helper; the rest of the architecture does not change.

## Stage 1. Tracker

**Goal:** the program records a day reliably. Scope: 3–4 weeks.

| Contents | Details |
|---|---|
| Repository foundation | Structure, CI on Linux and macOS, linters, dependency checks, issue templates, ADRs |
| Model and storage | Types, time arithmetic, SQLite, migrations |
| macOS collector | Application, title, document, idle, sleep, lock |
| Addresses | Safari and Chromium-based browsers |
| Replay | Recording and playing back streams, the first recorded days |
| Privacy | Pause, exclusions, private windows, query string removal |
| UI | Menu bar icon, the day's activity list, permissions screen |
| CLI | `status`, `today`, `doctor` |
| MCP, read-only | `horarium mcp` over stdio: `overview`, `timeline_get`, `activities_query`, `stats_total`, `stats_top`; paginated, window text fenced, every call that reaches a tool in an audit file; no write tools, no approval, no socket ([ADR-0017](adr/0017-read-only-mcp-over-stdio.md)) |

**Exit criterion:** a week of use on the maintainer's machine with no gaps or crashes; daily totals differ from Timing by no more than 5%; property-based tests for time are green.

## Stage 2. Projects, rules, timeline

**Goal:** the product can be used instead of Timing, assigning time by hand and by rules. Scope: 4–6 weeks.

| Contents | Details |
|---|---|
| Projects | Tree, colors, billable flag, archive |
| Catalog, first version | Schema, loader, validation, 30 applications and 30 sites |
| Activities | Entity extraction, grouping |
| Assignment | Moving to a project from the list and the timeline |
| Rule engine | Conditions, decision order, conflicts, explanation |
| Rule editor | Creating from an activity, impact preview |
| Day timeline | Activity track and blocks by project |
| Reports | By project for a period, export to CSV and JSON |
| Import | Projects and history from a Timing export |

**Exit criterion:** the maintainer keeps their records only in Horarium for two weeks; at least 70% of time is assigned by rules; `rebuild` gives the same result.

## Stage 3. CLI and MCP

**Goal:** an AI agent sees the data and can suggest changes. Scope: 1–2 weeks.

| Contents | Details |
|---|---|
| Command layer | Permissions, audit log, output limits |
| Bridge | The read-only `horarium mcp` of Stage 1 forwards to the app over a Unix socket, with client approval; the audit file becomes the `agent_audit` table |
| Tools | The read tools exist from Stage 1; add suggest, and write behind a separate permission |
| Review queue | A screen where agent suggestions are accepted and declined |
| Rules as text | YAML export and import |
| Documentation | Connecting Claude Code, Codex, and other clients |

**Exit criterion:** an agent prepares a weekly report from one request and suggests rules for unassigned time; all its calls are visible in the log; without approval, a client gets nothing. (Until the bridge lands the read-only server of Stage 1 answers without approval, by [ADR-0017](adr/0017-read-only-mcp-over-stdio.md); this criterion holds again when it is replaced.)

A by-product is the benchmark for Stage 4: the quality of analysis by a large external agent on the same days.

## Stage 4. Local model

**Goal:** the product analyzes unassigned time and suggests rules by itself, with no network and no external agent. Scope: 4–6 weeks.

| Contents | Details |
|---|---|
| Model process | On-demand start, exit after idle time, behavior on battery |
| Registry and download | Variant choice, resume, checksum, license display |
| Cascade | Rules → similarity → model; response cache |
| T1 | Assigning entities to projects, schema-constrained answer |
| T2 | Rule suggestions verified against history |
| T3, T4 | Block names; suggestions for new projects |
| Autonomy levels | Off, suggest, assign confident; undo |
| Measurement | An open set in the repository, a private one locally; runs in CI |

**Exit criterion:** on the maintainer's private set, at least 80% of time is assigned correctly, auto-assignments are at least 95% precise, and at least half of the suggested rules are accepted; analyzing a day takes minutes; recording is not interrupted when the model crashes.

The thresholds are proposals. Final values are fixed after Stage 0.

## Stage 5. Time entries, timers, meetings

**Goal:** from activity to records usable for invoices. Scope: 3–4 weeks.

| Contents | Details |
|---|---|
| Time entries | A separate layer on top of activity; creation from a block in one step |
| Suggested entries | The day's blocks with names from the model |
| Timer | Start and stop from the menu bar and over MCP |
| Return from idle | The "what were you doing" question |
| Calendar | Events on the timeline, one-step entry |
| Meetings | Call detection, an entry suggestion when it ends |
| Rounding and billable flag | Rounding step, payment status, rates |
| Period closing | Protecting invoiced time from recomputation |

**Exit criterion:** the maintainer's week is closed by confirming suggested entries; a closed period does not change when rules are added.

## Stage 6. Catalog breadth

**Goal:** good recognition out of the box for other people's sets of applications. Runs in parallel with Stages 3–5; the result is summed up before the release.

| Contents | Details |
|---|---|
| Scope | 150 applications, 200 sites |
| Deep methods | Folder and command in terminals, working folder in IDEs, URL in Firefox, fields from the Accessibility tree with consent |
| Sample collection | `catalog sample` with anonymization |
| Coverage | `doctor --coverage`, a coverage page in the documentation |
| Model drafts | T5 with verification by examples |
| Community contribution | Guide, issue template, CI check |

**Exit criterion:** for three to five first users with different professions, at least 90% of time is recognized at level L1 or higher.

## Stage 7. Release 1.0

**Goal:** the product can be handed to a stranger. Scope: 3–4 weeks.

| Contents | Details |
|---|---|
| First run | Permissions, model choice, import, first projects |
| Reports | XLSX and print, saved reports |
| Distribution | Signing, notarization, DMG, Homebrew, signed updates |
| Documents | Privacy policy, threat model, guide, website |
| Languages | English and Russian |
| Quality | Measuring load and memory against targets, UI accessibility, testing on macOS betas |
| Procedures | Vulnerability reporting, shipping fixes |

**Exit criterion:** installation and the first analyzed day without the author's help; all architecture target figures measured and published; the manual Mac checklist passed.

## After 1.0

| Direction | What it gives |
|---|---|
| Tracking AI agent work | Agent sessions and commits as sources: you can see what the person did and what the agents did |
| Windows | A second collector behind the same interface |
| Apple system model | Analysis without downloading weights |
| Sync between one's own computers | End-to-end encrypted, with no server that can access the data |
| Built-in exports | Odoo, Jira, Harvest, on request |
| iPhone Screen Time import | Parity with Timing |
| Database encryption | Key in the keychain |
| Intel Mac | Without the model |

Team features and invoicing are not planned until there is a confirmed request.

## Feature parity with Timing

Pricing tiers are as published on timingapp.com/pricing on 8 December 2026.

| Timing feature | Timing tier | Horarium |
|---|---|---|
| Recording applications, documents, sites | All | Stage 1 |
| Dropping private tabs, exclusion list | All | Stage 1 |
| Projects, moving, rules | All | Stage 2 |
| Day timeline | All | Stage 2 |
| Basic reports | All; limited on Professional | Stage 2 |
| Time entries and timers | All | Stage 5 |
| MCP server | Connect only | Stage 1 (read-only), Stage 3 (complete) |
| API and scripting | Connect; partly Expert | Stage 1 reads, Stage 3: CLI and MCP |
| AI summaries, activity grouping | Expert and Connect | Stage 4, local |
| Automatic entry creation | Expert and Connect | Stage 5 |
| Calendar, meeting detection | Expert and Connect | Stage 5 |
| Rounding and payment status | Expert and Connect | Stage 5 |
| Tracking conversations in ChatGPT, Claude, Cursor | Not stated | Stage 6, catalog |
| Advanced reports, XLSX, PDF, HTML | Advanced settings, from Expert | Stage 7 |
| iPhone Screen Time import | Expert and Connect | After 1.0 |
| Sync between Macs | All | After 1.0 |
| Windows | Beta | After 1.0 |
| Web app | Full, from Expert | Not planned |
| Teams | Connect | Not planned |
| ClickUp, Linear, Clio, GrandTotal integrations | Expert and Connect | Through an agent over MCP |
| **Local model: assignment and rule suggestions with no network** | No | Stage 4 |
| **Open app catalog** | No | Stages 2 and 6 |

## First tasks

Work starts with these; each is a separate task with acceptance criteria.

| # | Task | Stage |
|---|---|---|
| 1 | Collector prototype: title and document of the active window from Rust | 0, P1 |
| 2 | Prototype: tab URL in Safari, Chrome, Arc, Firefox | 0, P1 |
| 3 | Export a week from Timing, describe the format, build a labeled set | 0, P2, P4 |
| 4 | Measurement rig: dataset → model → metrics; run three candidates | 0, P2 |
| 5 | Empty Tauri app (done); embedded `llama-server`, signing and notarization (deferred to Stage 7) | 0, P3 |
| 6 | CI: Linux and macOS, linters, dependency checks | 0, P5 |
| 7 | Write up ADR-0001…0008 based on the check results | 0 |
| 8 | `model`: types and time arithmetic with property-based tests | 1 |
| 9 | `store`: `raw_span` schema, migrations, flush every 5 seconds | 1 |
| 10 | `collector-api`: snapshot, span merging, replay | 1 |
| 11 | `collector-macos`: application, title, idle, sleep | 1 |
| 12 | Menu bar and permissions screen | 1 |

## Maintainer actions

| When | What |
|---|---|
| In Stage 0 | A Mac for the checks; a week of Timing history |
| Before Stage 7 | An Apple Developer Program account |
| After Stage 0 | A "go on" decision based on the report; confirmation of the stack |
| From Stage 1 | Daily use on their own machine; checking tasks labeled `needs-mac` |
| Before Stage 6 | Three to five first users with different sets of applications |
