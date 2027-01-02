# Horarium: architecture

Date: 8 December 2026. Status: Accepted baseline. Changes go through ADRs (docs/adr/).

The implementation plan is in [`roadmap.md`](roadmap.md).

## 1. Purpose and scope

Horarium is an open-source automatic time tracker for macOS. It records which applications, documents, and websites a person works in, assigns that time to projects, and prepares reports. In terms of features it is a functional counterpart of Timing. The differences:

- a built-in local language model assigns activity to projects and suggests rules;
- access for AI agents over MCP is part of the product and works locally;
- knowledge about applications lives in an open catalog that the community extends;
- data never leaves the computer, and no account is needed.

### Goals for version 1.0

| # | Goal |
|---|---|
| G1 | Record activity continuously and unobtrusively: application, window title, document, page URL, idle time |
| G2 | Assign time to projects with rules that a person can read and correct |
| G3 | Use a local model to assign unrecognized activity to projects and to suggest new rules |
| G4 | Recognize a large number of applications and websites well: not "Chrome, 3 hours" but "repository X, task Y" |
| G5 | Give an AI agent the same access as a person: read, suggest, write, with the owner's permission |
| G6 | Show the day as a timeline and turn it into time entries and reports |

### Not in 1.0

Screen recording and screenshots, cloud sync, team features, a web version, mobile apps, invoicing, cloud models, Windows, and Linux. Some of these are listed in the plan after 1.0.

### Legal boundary

We replicate the purpose, not the product. The Timing name, design, icons, and text are not used. A user's own data moves over only through Timing's standard export.

### Target figures

These are targets for the prototype, not measured values.

| Metric | Target |
|---|---|
| Load while recording | under 1% of one core on average |
| Memory without a loaded model | up to 150 MB |
| Data lost in a crash | at most 5 seconds of recording |
| Model | loaded only for the duration of an analysis run, unloaded after idle time |
| Network | no requests without an explicit user action, except the update check (which can be turned off) |

## 2. Principles

Tasks and reviews refer to these items. Violating any of them is a reason to stop a PR.

| # | Principle |
|---|---|
| I1 | **Everything is local.** Activity data does not leave the computer. The network is needed only to download the model and updates, and both actions are visible to the user |
| I2 | **Raw records are immutable.** Once a span is released (§5) it changes only through an explicit privacy action of the user: deleting a time range, or the retention period the user configured. Derived layers are recomputed from raw records and the primary decisions (§7) with the same result |
| I3 | **Rules decide, the model suggests.** The final distribution of time is explainable: every assignment records its source: person, import, agent (with the client's name), rule, or model |
| I4 | **Everything works without the model.** The tracker, rules, reports, and MCP do not depend on it being present |
| I5 | **Knowledge about applications is data.** Support for a new application is added as a catalog file with examples, not as code |
| I6 | **The core knows nothing about the platform.** macOS code lives only in the collector; everything else is built and tested on Linux from recorded events |
| I7 | **A person's assignment is never overwritten.** No import, rule, model, or agent changes a manual assignment; no rule, model, or agent changes an imported one; no rule or model changes an agent's assignment. Nothing changes a closed period except a person reopening it, or a privacy action (I2) deleting the range |
| I8 | **Text from windows is untrusted input.** Titles and URLs are not executed, not interpolated into markup, and cannot steer the model or an agent |

## 3. System overview

```mermaid
flowchart LR
  subgraph OS["macOS"]
    SYS["System events and Accessibility"]
  end
  subgraph APP["Horarium app: one process"]
    COL["Collector"]
    CAT["App and site catalog"]
    DB[("SQLite")]
    ACT["Activity builder"]
    RUL["Rule engine"]
    SUG["Suggester"]
    CMD["Command layer"]
    UI["UI"]
  end
  LLM["Model process"]
  BRIDGE["CLI and MCP bridge"]
  AGENT["AI agent"]

  SYS --> COL --> DB
  DB --> ACT
  CAT --> ACT
  ACT --> RUL --> DB
  ACT --> SUG
  SUG <--> LLM
  SUG --> DB
  CMD --> DB
  UI --> CMD
  BRIDGE --> CMD
  AGENT --> BRIDGE
```

### Processes

| Process | What it does | When it runs |
|---|---|---|
| App | Collection, storage, rules, UI, menu bar icon | Always, from login |
| Model process | Answers suggester requests | Only during an analysis run; exits after idle time |
| CLI and MCP bridge | Terminal commands and the entry point for agents; talks to the app over a local socket from Stage 3. Until then the CLI reads the database, read-only, and the app's status file ([ADR-0015](adr/0015-cli-reads-the-database.md)), and `horarium mcp` is a read-only MCP server that does the same ([ADR-0017](adr/0017-read-only-mcp-over-stdio.md)) | On demand |

The model runs in a separate process on purpose: if it crashes or runs out of memory, recording does not stop, and memory is freed when the process exits.

### Data path

1. The collector receives a snapshot from the system: application, window, document, URL, state.
2. Identical consecutive snapshots are merged into a **raw span** and written to the database.
3. The activity builder applies the catalog: it extracts entities (repository, file, channel, task) from the title and URL.
4. The rule engine assigns the activity to a project.
5. The suggester groups what is left unrecognized and passes it to the model; the model's answers become suggestions.
6. A person, or an agent with the Write level (§10), accepts or declines the suggestions; a declined suggestion is recorded in its `suggestion` status (the `rejection` table holds only a person's undo of an applied model assignment, §7). An accepted assignment is stored with the source of whoever accepted it (person or agent). An accepted rule becomes a rule that records who approved it: the person or `agent:<client>` (§8). The model never accepts a suggestion and never puts a rule into effect. Separately, under "Assign confident", an individual assignment can be applied without anyone accepting it; it has the source model and can be undone in one action (§9).
7. The UI, CLI, and MCP read and change data only through the command layer.

## 4. Stack

| Layer | Choice | Why | Rejected alternative |
|---|---|---|---|
| Core | Rust | One language for collection, logic, and MCP; strict typing for time calculations; tests on Linux | Swift: ties the core to Apple |
| Shell | Tauri 2 | Menu bar icon, updates, signing and notarization out of the box; small size | Electron: heavier on memory for a program that runs all day |
| UI | React, TypeScript, Vite | Runs in an ordinary browser on fixture data, so an agent can check it in CI on Linux | SwiftUI: more native, but can only be checked on a Mac |
| Storage | SQLite (WAL, FTS5) via `rusqlite` | One file, transactions, full-text search, maturity | A custom file format |
| Collection on macOS | Rust with bindings to Accessibility and AppKit | No second language and no extra process | A Swift helper is the fallback if the bindings fall short |
| Model | `llama-server` from llama.cpp, GGUF format | Answers strictly follow a JSON schema, acceleration on Apple Silicon, wide choice of models | MLX: Apple only; Ollama: needs a separate installation |
| MCP | Official Rust SDK | One process and a command layer shared with the UI | A separate Node server |
| Types between Rust and TS | Generated from Rust | The UI does not drift from the core | Manual duplication |

The main argument for a web UI is the way the project is developed: agents work on it daily, and they run on Linux. A UI that opens in a browser on recorded data can be checked automatically; a native one cannot. The price is a less Mac-like look. This is the most expensive decision to reverse, so it is recorded in ADR-0001, which Stage 0 confirmed.

## 5. Collection on macOS

### Signals

| Signal | Source | Permission | Status |
|---|---|---|---|
| Active application | `NSWorkspace` notifications | none | Known method |
| Window title | Accessibility: `AXFocusedWindow` → `AXTitle` | Accessibility | Known method |
| Document path | Accessibility: `AXDocument` | Accessibility | Known method; not available in every app |
| Address in Safari, Chrome and relatives, Arc | Apple Events; for Chrome also Accessibility: `AXDocument` | Automation, separately for each browser; for Chrome, Accessibility is enough | Stage 0 check P1: Chrome's `AXDocument` carries the page address, so Chrome needs no Automation; Safari and Arc are not tried yet |
| Address in Firefox and relatives | Accessibility tree | Accessibility | AppleScript is unavailable there; verified in Stage 0 check P1: the address comes from the Accessibility tree in 78% of samples |
| Idle time | Time since last input | none | Known method |
| Sleep, lock, user switch | System notifications | none | Known method |
| Call or meeting | Microphone and camera in use | none | Hypothesis; verify in Stage 5 |
| Activity without input (video, calls) | System assertions that prevent display sleep | none | Hypothesis; verify in Stage 5 |
| Calendar events | EventKit | Calendar, optional | Known method |
| Titles of apps without Accessibility support | System window list | Screen recording, optional, off by default | This is what Timing does, according to its help pages |

There is one required permission: Accessibility. Screen recording is not requested. The last row of the table is a separate switch for rare applications, and the screen itself is not recorded.

### Algorithm

- The collector reacts to system notifications and also polls the active application once per second, because not all programs report title changes. Background applications are not recorded.
- A span is closed when any field of the snapshot or the time zone changes, and on idle, sleep, and lock. Idle, locked, and asleep time is recorded with that state; locked and asleep spans carry nothing about the screen.
- A closed span is released only once it can no longer turn out to be idle. The unreleased spans, the open one last, are flushed to disk every 5 seconds.
- Duration is computed from a monotonic clock. The first timestamp of an unbroken run comes from the system clock, but is no earlier than the previous position plus the monotonic time since it; later ones are advanced by the monotonic clock, so adjacent spans meet exactly. So a system clock set back never puts a run on time that has passed ([ADR-0013](adr/0013-pause-and-run-start.md)). A run that would start more than 24 hours ahead of the system clock starts at the system time instead, in a new timeline, so that a clock once set far ahead does not pin later runs ([ADR-0016](adr/0016-timelines.md)). A jump in the system clock does not distort durations. The exception is locked and asleep time: the monotonic clock may stop during sleep, so it extends to the system time of the next observation.
- Time that was not observed (a privacy filter, a pause, a long silence while active) is left without a span ([ADR-0010](adr/0010-snapshot-stream-and-replay.md)).

### Idle time

The default threshold is 3 minutes, as in Timing. When idle time is detected, active time ends at the moment of the last input, not at the moment of detection, including spans that closed in between because a window changed by itself. The collector reports the time since the last input; the core applies the threshold. Time without input but with signs of activity (a call, a video) is not counted as idle. On return, the app can ask "what were you doing"; this is a setting.

### Privacy during collection

Filters run before anything is written to the database. A filter that withholds a snapshot sends a gap in its place, and a pause sends one when it starts and nothing until it ends, so that the previous span does not cover the withheld time:

- a private browsing window is dropped where the browser reports it: Chromium-family browsers with Automation allowed, and a Chromium window whose title carries an incognito marker (`(Incognito)`, `(InPrivate)`, `(Private)`) when Automation is declined. Where it cannot otherwise be known (Safari, Firefox, Automation declined), only the application is recorded unless the person turns recording on for that browser, accepting that its private windows are recorded too; a browser Horarium does not know is recorded like any application ([ADR-0014](adr/0014-browser-addresses-and-private-windows.md));
- applications and sites on the exclusion list are not recorded; password managers are on it by default;
- from a URL, the host and path are kept, and the query string and fragment are dropped; exceptions are defined by the site catalog (for example, a search query);
- the filter is one step in the core, with the exclusion list as data ([ADR-0012](adr/0012-privacy-filter.md));
- there is a pause for a set time ([ADR-0013](adr/0013-pause-and-run-start.md)) and a "forget the last N minutes" command.

### Collector interface

The core receives snapshots of one kind from any source:

```rust
pub struct Snapshot {
    pub at: Timestamp,              // system time and time zone
    pub mono: MonotonicInstant,     // for duration
    pub idle_for: Duration,         // time since the last input
    pub app: AppRef,                // bundle identifier, name
    pub window_title: Option<String>,
    pub document: Option<PathBuf>,
    pub url: Option<Url>,           // as read; the privacy filter strips it
    pub method_field: Option<String>, // text an extraction method read (ADR-0019); untrusted
    pub state: ReportedState,       // Active | Locked | Asleep; the core derives Idle
    pub signals: Signals,           // call, full-screen video, etc.
    pub private: bool,              // a private browsing window
}

pub enum Input {
    Snapshot(Box<Snapshot>),
    // nothing is recorded from here
    Gap { at: Timestamp, mono: MonotonicInstant, idle_for: Duration },
}

pub trait Collector {
    fn subscribe(&mut self, sink: SnapshotSink) -> Result<(), CollectorError>;
    fn permissions(&self) -> PermissionReport;
    // the collector's clocks now; the app pauses and forgets time on them
    fn moment(&self) -> Option<Moment> { None }
}
```

Implementations: `MacCollector` and `ReplayCollector`. The second reads a recorded stream from a file in the [replay format](formats/replay.md); all core tests are built on it. Its clocks stand at its last input. A sink receives `Input` values. A Windows collector will later implement the same interface.

### Distribution constraints

Accessibility is incompatible with the App Store sandbox. The app is distributed directly: Developer ID signing, notarization, hardened runtime, and the Apple Events entitlement.

## 6. App and site catalog

The catalog answers goal G4 and is the main source of small daily tasks.

### Why it is needed

A window title is free text. Recognition quality depends on whether an **entity** can be extracted from it: a repository, a working folder, a file, a channel, a task number. Both the rules and the model work on entities. Without the catalog, the model receives noise such as "● main.rs — proj (Workspace) — Edited".

### Support levels

| Level | What it gives | How it is provided |
|---|---|---|
| L0 | Application, title, document path | Works for any program with no setup |
| L1 | Fields from the title: file, working folder, channel, subject; stripping of counters and markers | A profile with patterns |
| L2 | Page URL, the terminal's current folder, fields from the Accessibility tree | A profile that names the extraction method |
| L3 | Data that is not in the window | A separate source: a browser extension, a shell hook |

### App profile

```yaml
# catalog/apps/vscode.yaml
id: vscode
family: vscode                  # Cursor, VSCodium, and others inherit the profile
bundle_ids: [com.microsoft.VSCode, com.microsoft.VSCodeInsiders]
category: development
title:
  strip: ['^● ']
  patterns:
    - '^(?P<file>.+) — (?P<workspace>.+)$'
entity: { kind: workspace, from: '{workspace}' }
examples:
  - title: '● rules.rs — horarium'
    expect: { file: 'rules.rs', workspace: 'horarium' }
```

### Site profile

```yaml
# catalog/sites/github.com.yaml
hosts: [github.com]
category: development
url:
  patterns:
    - '^/(?P<org>[^/]+)/(?P<repo>[^/]+)/pull/(?P<pr>\d+)'
    - '^/(?P<org>[^/]+)/(?P<repo>[^/]+)'
entity: { kind: repo, from: '{org}/{repo}' }
examples:
  - url: 'https://github.com/acme/shop/pull/42'
    expect: { org: 'acme', repo: 'shop', pr: '42' }
```

### Catalog rules

- **Families.** Chromium-based browsers, JetBrains IDEs, and VS Code-based editors are described once; a family member adds only its identifiers and differences.
- **Entity key.** A normalized triple of source, kind, and identifier, for example `github.com:repo:acme/shop`. This is the unit of project assignment and the unit of a model decision. The source, normalization and string form are fixed in [ADR-0022](adr/0022-entity-key.md).
- **Examples are required.** A profile without examples fails CI. Examples are run as tests.
- **Data only.** A profile contains no executable code. Patterns are handled by an engine with linear running time, so a third-party profile cannot hang the app.
- **Format.** Fields, inheritance and URL stripping are defined in [ADR-0009](adr/0009-catalog-profile-format.md) and [`catalog/schema.json`](../catalog/schema.json).
- **Locales.** Localized title markers ("Private Browsing", "Edited") are listed in the profile per language. This field is not yet part of the format; see [ADR-0009](adr/0009-catalog-profile-format.md).
- **Expensive methods need consent.** Reading the Accessibility tree in Electron apps can slow them down, so it is enabled separately for each application.

### How the catalog grows

- `horarium catalog sample <app>` exports anonymized title samples for preparing a profile: digits and names are replaced, structure is kept.
- `horarium doctor --coverage` shows the share of tracked time by support level and a list of the applications that would gain the most from a profile.
- The local model can draft a profile from samples; the draft is accepted only after its examples pass.

### First wave

| Group | Examples | What we extract |
|---|---|---|
| Browsers | Safari, Chrome, Arc, Edge, Brave, Firefox | Address, tab title, private window flag |
| Editors and IDEs | VS Code, Cursor, JetBrains, Xcode, Zed | Working folder, file |
| Terminals | Terminal, iTerm2, Ghostty, Warp | Current folder, command |
| Communication | Slack, Telegram, Teams, Mail | Channel or contact, subject |
| Meetings | Zoom, Meet, Teams, FaceTime | Fact and duration of a call |
| Documents | Office, iWork, Notion, Obsidian, Figma | Document name, workspace |
| AI assistants | ChatGPT, Claude | A separate conversation |
| Sites | GitHub, GitLab, Jira, Linear, Google Docs, Odoo | Repository, task, document, record |

The target for 1.0 is 150 applications and 200 sites. Quality is judged not by the number of profiles but by the share of time at level L1 or higher on first users' machines: at least 90%.

## 7. Data model

### Layers

```mermaid
flowchart LR
  RAW["Raw spans"] --> ACT["Activities with entities"]
  ACT --> ASG["Project assignments"]
  ASG --> ENT["Time entries"]
  ENT --> REP["Reports"]
```

Primary decisions are keyed by a time interval and an entity key, never by an activity id: activities are derived and their boundaries may change after a catalog update. A rebuild maps each decision onto the activities it overlaps. A decision keeps the entity key it was made with; how stored decisions follow a catalog update that changes the key extracted from the same spans is still open (§17).

The inputs of a rebuild are the raw spans and the **primary decisions**: manual, imported and agent assignments, applied model assignments, rejections, and every assignment in a closed period or a compacted range. Model output is not deterministic and a person's decision cannot be recomputed, so these are stored, not derived. Activities and rule assignments outside closed periods and compacted ranges are rebuilt from the inputs with the `horarium rebuild` command.

### Tables

| Table | Contents | Nature |
|---|---|---|
| `raw_span` | Start, end, time zone, source, timeline, application, title, URL, path, method field, state, presence signals; after retention compaction, the entity key in place of title, URL and method field | Primary; a released row is modified or deleted only by the privacy actions in I2 (range deletion, retention compaction) |
| `app` | Bundle identifier, name, catalog profile | Reference |
| `activity` | Interval, application, cleaned title, fields, entity key | Derived |
| `project` | Project tree: name, color, billable flag, rate, archive | Primary |
| `rule` | Condition, project, origin, approver, state | Primary |
| `assignment` | Time interval and entity key (or application, if there is no entity) → project, decision source (person, `import`, `agent:<client>`, rule, model with its model id and prompt version), confidence | Primary: person, import and agent assignments; applied model assignments, which are kept as history even where a higher-priority source in §8 now wins; and all assignments in a closed period or a compacted (expired) range. Derived: rule assignments elsewhere. Neither an import nor an agent writes inside a closed period or a compacted range |
| `rejection` | Time interval and entity key (or application, if there is no entity), project, who rejected it | Primary. A person's undo of a model assignment; the model does not propose that project for it again. Only a person writes rejections: a person or an agent declining a suggestion is recorded in the `suggestion` status, and an agent overrides a model assignment with its own assignment. A rule assignment is undone with a manual assignment, possibly to "no project" |
| `suggestion` | Model or agent suggestion, rationale, status | Primary |
| `time_entry` | Project, interval, title, note, billable flag | Primary |
| `period_lock` | Closed periods and compacted (expired) ranges: interval, kind, date | Primary |
| `model_run` | Model, prompt version, input hash, response, duration | Log |
| `agent_audit` | Time, client, command, parameters, result | Log |

### Invariants

- Spans from one source do not overlap within a timeline. Rows of different timelines can overlap; a read shows the higher timeline where two cover the same instant, and cuts the lower one around it ([ADR-0016](adr/0016-timelines.md)). Everything below the store sees only spans as read.
- The sum of activity time for a day equals the sum of active raw spans as read.
- Recomputing the derived layers with the same rules, the same catalog and the same primary decisions gives the same result.
- Closing a period stores its assignments as they are. A rebuild leaves them untouched; they change only after a person reopens the period.
- A privacy action (I2) overrides a closed period, as I7 allows: deleting a time range also deletes the decisions and entries inside it.

### Time

Timestamps are stored in UTC together with the time zone at the moment of recording. The day is determined by the local time of the record, not by the current time zone, so travel does not reshuffle past days. Daylight saving transitions and intervals that cross midnight are covered by property-based tests.

### Storage

The database lives in `~/Library/Application Support/Horarium/`, with owner-only permissions. Schema migrations are one-way and numbered; a backup is made before an existing database is migrated. A range deletion also deletes these backups, which may hold the deleted time. The retention period for raw titles and URLs is configurable. It is one of the user's privacy actions allowed by I2: when it expires, titles, URLs and method fields in raw spans are replaced by the entity keys already extracted from them, and durations and totals are kept. Before compacting, the effective assignments of the expired range are stored as primary decisions, exactly as when a period is closed, so rules on titles or URLs that no longer match cannot change the past. A compacted range is protected like a closed period: rebuilds and new rules leave it untouched. A span with no entity key keeps only its application. The same compaction applies to every copy of the text: activity titles, `suggestion` rationales, `model_run` inputs and responses, and `agent_audit` parameters and results. In the two logs only that text is replaced: the model, prompt version, input hash and duration of a run, and the time, client and command of an audit entry, are kept. Time entries are deliberately excluded: their title and note are the person's own text, even when prefilled from an activity, and they change only when the person edits them or deletes the range (I2).

Database encryption is not part of 1.0: FileVault protects the disk, and file encryption does not protect against a program running as the same user. A variant with a key in the keychain is planned after 1.0.

## 8. Rules

### Rule format

```yaml
- id: r_0142
  project: clients/acme/warehouse
  when:
    all:
      - app.family: jetbrains
      - field.workspace: { starts_with: '~/work/acme/' }
  origin: model          # manual | confirmation | model | agent | import
  approved_by: user     # user | agent:<client>
```

Conditions are built from activity fields: application and family, bundle identifier, title (contains, pattern), URL host and path, file path, catalog fields, overlap with a calendar event. Conditions are combined with "all", "any", and "not".

### Decision order

1. A manual assignment, otherwise an imported one. Where both cover the same time, the manual assignment wins and the imported one stays as history. An import is started by a person from a file (Timing's standard export, §10) and, like an agent, cannot write inside a closed period or a compacted range.
2. An agent assignment. An agent may replace its own or another agent's assignment, never a manual or imported one, and cannot write inside a closed period or a compacted range. A replaced agent assignment is not kept as a primary decision; `agent_audit` records the change.
3. A rule. If several match, the more specific one wins; rules of equal specificity and different projects are a conflict, which is shown to the person ([ADR-0023](adr/0023-rule-specificity.md): how specificity is ranked, why there is no priority, disabled and archived). A conflict is not a decision, and steps 4 and 5 do not apply to it: a model assignment does not choose between two rules.
4. An applied model assignment. It only ever applies where none of the sources above decides; if a rule added later matches, the rule wins and the model assignment stays as history: the stored model assignment is not changed, and the rule assignment is derived on top of it, so a rebuild reproduces both the model history and the effective rule assignment. Turning automatic assignments off stops new ones; existing ones stay until a person undoes them. A project the person rejected is never applied again.
5. Otherwise, "unassigned".

### Properties

- **Determinism.** The engine is a pure function of the activity, the rule set, the catalog and the primary decisions.
- **Preview.** Before saving, you can see how much past time a rule affects and which assignments change. Protected time (person, agent and import assignments, closed periods, compacted ranges) is shown as unaffected.
- **Explanation.** For any stretch of time you can ask "why is this project here" and get the rule, with its origin and who approved it, or the author of the decision.
- **Pinned decisions.** When a person confirms an "entity → project" pair, it is saved as an exact-match rule. Apart from rejections, there is no separate memory mechanism.
- **Text form.** Rules can be exported to and imported from YAML, for storage in git and for agents.

## 9. Local model

### Tasks

| # | Task | Input | Output |
|---|---|---|---|
| T1 | Assign to a project | A group of activities for one entity, the list of projects | A project, "none", or "new"; confidence |
| T2 | Suggest a rule | Confirmed assignments and similar activities | A rule condition |
| T3 | Name a block of time | The block's activities | A short description for the timeline and the time entry |
| T4 | Suggest a project | A cluster of unassigned time with no suitable project | Name and composition |
| T5 | Draft a profile | Title samples from an application | Catalog patterns |

The built-in model does not answer free-text questions ("what was I working on in March"). That is a job for an external agent over MCP.

### Cascade

The model is the last and most expensive step:

1. **Rules.** They cover most of the time.
2. **Similarity.** An entity similar to already labeled ones (same family, shared path prefix, same repository organization) gets a suggestion without the model.
3. **Model.** Only on the remainder, and only in groups: one decision per entity, not per span. The expected volume is tens of entities per day; this is verified in Stage 0.

### "Suggest and verify"

A small model makes mistakes, so its output is not applied directly.

- **Format.** The answer is constrained by a JSON schema. The project is chosen from a list of existing identifiers and two special values; the model cannot invent a project or return arbitrary text.
- **Rule check.** A suggested condition is run against the labeled history. It is rejected automatically if it captures time that a person, an agent or an import assigned to another project, or if its precision is below the threshold.
- **Confirmation.** The model never puts a rule into effect itself, at any autonomy level. A rule it suggests takes effect only after a person agrees, or after an agent the person gave the Write level (§10) accepts it; the rule records who approved it (§8). Only individual assignments can be applied automatically, and only if the setting is on.

### Autonomy levels

| Level | Behavior |
|---|---|
| Off | The model is not loaded |
| Suggest (default) | Everything goes to the review queue |
| Assign confident | High-confidence assignments are applied immediately, marked, and can be undone in one action |

### Execution

- The model runs as a separate `llama-server` process of a pinned version. It is reached over a local channel with a one-time key.
- A run starts from the "Analyze" button and on a schedule. On battery and in low-power mode, scheduled analysis is postponed.
- After a few minutes of idle time, the process exits.
- Responses are cached by input hash, model id and prompt version; re-analyzing the same day with the same model and prompt does not call the model. Answers from a user's own server are not cached (see Model management).

### Model management

Weights are shipped neither in the repository nor in the installer. Several models can coexist ([ADR-0011](adr/0011-several-local-models.md)). The model registry is a file in the repository that ships with the app. Each entry has an id, display name, source (Hugging Face repository and quantization in `-hf` notation, plus the revision and file name), sha256, size, license with a link to its text, minimum memory, prompt version, measured metrics (share of time correct, auto-assignment precision with its threshold, latency per day on a reference Mac) and a `default` flag set on exactly one entry. Download resumes after interruption, verifies the checksum, and happens only on an explicit user action.

- **Default.** Chosen by measured quality on the maintainer's private set and the public synthetic sets, not by size.
- **First run.** The app shows the default with its size, and also offers the lighter alternative when the machine has less memory or disk than the default needs.
- **Switching.** A model is downloaded on demand, after a check that the disk has room for it next to the one in use; the previous one stays in use until the new one passes a health check, and stays on disk until the person deletes it. Unused models can be deleted. An app update that changes the default does not download or switch by itself.
- **History.** Applied model assignments and `model_run` rows record the model id and prompt version (I3). Switching never rewrites past decisions: a rebuild uses the stored ones.
- **Unmeasured models.** A user-supplied GGUF file, or a user's own server on the same computer with an OpenAI-compatible API, is allowed and labeled "unmeasured". A server is accepted only on a loopback address or a Unix socket; requests to it ignore proxy settings and follow no redirects; its answers are not cached, because the weights behind a name can change; and every executor's answer is validated against the JSON schema by the app.

The current candidates for the default are Gemma 4 E4B (about 5 GB, best in Stage 0 check P2) and Qwen3.5-4B (about 2.7 GB, close second). P2 measured each model alone on one person's history, and neither reached 80%; Phi-4-mini was far behind and is not a candidate. Licenses are checked against the model cards. No entry is added with an unconfirmed license; Gemma 4's (Apache 2.0) was confirmed on 2026-12-10. Machines with 8 GB of memory need a separate, smaller variant.

### Other executors

The suggester works through a single interface, and there can be several implementations:

- the built-in `llama-server` is the main one;
- Apple's system model (Foundation Models) comes after 1.0: it needs no download, but quality must be measured and language support checked;
- a user's own local server with a compatible API (Ollama, LM Studio) is available for those who want it, labeled "unmeasured" (see Model management);
- there are no cloud executors in 1.0.

### Quality measurement

Without measurement you can neither choose a model nor change prompts.

| What | How |
|---|---|
| Open set | Synthetic labeled days, kept in the repository |
| Private set | The user's own history, including a Timing export with projects; never leaves their machine |
| Metrics | Share of time assigned correctly; precision of auto-assignments at a given threshold; share of accepted rules; time to analyze a day; memory |
| In CI | A small open set on every change to prompts and the registry; the full set nightly |
| Change rule | A regression in metrics blocks the merge; prompt versions are numbered and stored in `model_run` |

## 10. Interfaces

### Command layer

The UI, CLI, and MCP call one set of typed commands. Permission checks, input validation, and audit logging happen in it once, so an agent has no way around the rules that apply to a person.

For development, the same layer starts as a local server on a fixture database: `horarium serve --fixture`. The UI opens in an ordinary browser.

### Screens

| Screen | Purpose |
|---|---|
| Day timeline | Activity track, blocks by project, time entries, calendar events |
| Review | Suggestion queue: accept, decline, correct; rule preview |
| Activities | List by application, site, and entity; moving to a project |
| Projects | Tree, colors, rates, archive |
| Rules | List, editor, conflicts, hit statistics |
| Reports | Period, grouping, rounding, export |
| Settings | Privacy, exclusions, model, permissions, agents |
| Menu bar | Today's total, current project, pause, timer |

Settings → Model lists the registry entries with size, license, measured quality and whether each is downloaded. From it a person switches (which downloads on demand), deletes unused models, or points to an unmeasured one, labeled as such (§9).

UI languages from the first release are English and Russian.

### CLI

`status`, `today`, `report`, `export`, `rules apply --dry-run`, `rebuild`, `catalog test`, `catalog sample`, `doctor`, `eval`, `mcp`.

`status`, `today` and `doctor` work without the app running: they change nothing and create no file ([ADR-0015](adr/0015-cli-reads-the-database.md)). `mcp` before Stage 3 is the read-only server of [ADR-0017](adr/0017-read-only-mcp-over-stdio.md): it changes nothing in the database and creates one file, its audit file.

### MCP

Stage 1 has the read half of what follows: `horarium mcp` as a stdio server with the Read tools `overview`, `timeline_get`, `activities_query`, `stats_total` and `stats_top`, reading the database as the CLI does, with no approval, no socket and an audit file in place of the `agent_audit` table ([ADR-0017](adr/0017-read-only-mcp-over-stdio.md)). The rest of this section is the design for Stage 3, which replaces that path.

**Transport.** The client launches `horarium mcp`; the bridge talks to it over stdio and forwards calls to the app through an owner-only Unix socket. No network port is opened by default. An HTTP variant on a local address is a separate setting for clients that need an address.

**Access.** Each client is approved in the app on first connection and gets one of these levels:

| Level | What it can do |
|---|---|
| Read | Activities, projects, entries, reports, rules |
| Suggest (default) | The same, plus creating suggestions, which go to the review queue tagged with the client |
| Write | Assignments, rules, time entries, projects, timer, applied directly; accepting and declining suggestions. Granting this level is the person's agreement, given in advance, to what the client writes: the agreement that §9 ("Suggest and verify") requires before a rule takes effect. Assignments are stored with the source `agent:<client>`, rules with `approved_by: agent:<client>` (I3, I7). The client cannot change or disable a rule a person approved: such a `rule_save` becomes a suggestion |

**Tools.**

| Group | Tools |
|---|---|
| Read | `overview`, `projects_list`, `timeline_get`, `activities_query`, `unassigned_list`, `stats_total`, `stats_top`, `time_entries_list`, `rules_list`, `suggestions_list` |
| Suggest | `suggest_assignment`, `suggest_rule`, `suggest_time_entry`, `suggest_project` |
| Write | `assign`, `rule_save`, `suggestion_resolve`, `time_entry_save`, `project_save`, `timer_start`, `timer_stop` |

The set is comparable to Timing's local server: reading activities, projects, and entries, creating rules, and moving activities.

**Protection.** Responses mark titles and URLs as data, not instructions. Output is paginated and size-limited. All calls are written to `agent_audit`. Client approval guards against an accidental or surplus connection; it does not protect against a malicious program running under the same account, and the documentation says so plainly. A rule an agent saves or accepts applies to past time like any other rule, with the same protected time (§8); `rule_save` returns the impact preview a person would see; the automatic check of §9 applies to the model's suggestions, not to rules an agent or a person writes. Disabling such a rule, or all rules approved by one client, is one action on the Rules screen and returns the derived assignments to what the remaining rules give.

### Data exchange

- **Import:** Timing's standard export, with projects and history including assignments. It also serves as the private set for measuring the model. The exact set of fields in the export is verified in Stage 0.
- **Export:** CSV, JSON, XLSX; rounding to a set step.
- **External systems** (Odoo, Jira, Harvest) are filled in by an agent in 1.0: it reads Horarium over MCP and writes to the system through that system's own server. Built-in exports come after 1.0, on request.

## 11. Security and privacy

The tracker sees everything a person does. This is the most sensitive data on the machine.

| Threat | Mitigation | Residual risk |
|---|---|---|
| Leak over the network | No telemetry or error reports; the network is used only for model download and updates; an offline mode | none from Horarium; what a person's own model server does with the text is outside its control |
| Another program reads the database | Owner-only permissions | A program under the same account can read it; a complete solution is not possible |
| Sensitive content in titles and URLs | Exclusions, private windows, query string removal, cleanup patterns, range deletion | A secret in an URL path or a title ends up in the database |
| An agent takes too much | Client approval, levels, audit log, output limits. Before Stage 3 there is no approval: the person's own client configuration is the consent, and the audit file and output limits apply ([ADR-0017](adr/0017-read-only-mcp-over-stdio.md)) | An approved read agent sees everything its level allows; before Stage 3, any client the person or a repository configures sees all recorded history |
| Steering an external agent through a title | Window text is cleaned, cut and only under an `untrusted` key, and results and tool descriptions say it is data ([ADR-0017](adr/0017-read-only-mcp-over-stdio.md)) | A model can still be persuaded by text it reads; with other tools in its session (a write to Jira or Odoo) it can act on it. Documented, not preventable here |
| Steering the model through a title | The answer is constrained by a schema; the model takes no actions; rules are verified and approved by a person or a Write-level agent | A wrong suggestion; a wrong rule if a Write-level agent accepts it |
| A malicious title in the UI | Text is rendered only as text; strict content security policy; no remote content | none |
| Model substitution | Checksum from the registry for registry models; none for an unmeasured model | Trust in the weights source, or in the person's own file or server |
| Update or dependency substitution | Signed updates, pinned versions, dependency checks in CI, a component list with each release | Compromise of the signing key |
| A malicious catalog profile | Data only; linear-time engine; examples as tests; review | Wrong field extraction |
| Diagnostics | The bundle is assembled manually, sanitized, and shown before it is sent | none |

The privacy policy and the threat model are published in the repository as separate documents before the first public release.

## 12. Repository structure

```
crates/
  model/            domain types, time arithmetic
  store/            SQLite, migrations
  collector-api/    snapshot, collector interface, replay
  collector-macos/  the only place with macOS code
  catalog/          profile loading and validation, field extraction
  activities/       building activities and blocks
  rules/            rule engine, preview
  suggest/          cascade, model prompts, suggestion validation
  llm/              model process, registry, download
  reports/          reports, rounding, export
  commands/         command layer, permissions, audit log
  mcp/              MCP tools on top of the command layer
  cli/
  dependency-rules/ test-only: checks the dependency rules below
apps/desktop/       Tauri shell and UI
catalog/apps/       app profiles
catalog/sites/      site profiles
eval/               datasets and measurement tools
fixtures/           recorded event streams
docs/               architecture, adr/, privacy, threat model, catalog guide
```

Dependency rules are checked in CI:

- `model` depends on nothing;
- platform calls live only in `collector-macos` and `apps/desktop`;
- `rules`, `activities`, and `catalog` touch neither disk nor network;
- only `commands` accesses `store` from outside.

## 13. Testing

| Kind | What it checks | Where it runs |
|---|---|---|
| Property-based tests | Time arithmetic: midnight, daylight saving, overlaps, preservation of sums | Linux, every PR |
| Replay | A recorded stream → expected activities and assignments | Linux, every PR |
| Catalog examples | Each profile against its own examples; profile schema | Linux, every PR |
| Rule tables | Decision order, conflicts, preview | Linux, every PR |
| UI | Browser scenarios on a fixture database | Linux, every PR |
| Model measurement | The metrics from §9 | Linux: small set per PR, full set nightly |
| macOS build and unit tests | Compilation, the collector without system permissions | macOS runner |
| Mac check | Permissions, real applications, installation, update | Manually, by checklist, before a release |

The last row is a known limitation: cloud macOS runners cannot be granted the Accessibility permission in the usual way, so collection from real windows is not verified automatically. Tasks that touch the collector are labeled `needs-mac` and are not merged without a check on a Mac.

**Definition of done for a change:** tests, linters, and measurements are green; documents are updated when behavior changes; user-visible changes have a changelog entry; if an invariant from §2 is affected, there is an ADR.

## 14. Release and updates

- Developer ID signing and notarization. An Apple Developer Program account is required, and obtaining it is a maintainer action.
- A DMG image and a Homebrew formula.
- Updates are signed with a separate key and verified before installation.
- Versions follow SemVer; the database schema is numbered separately.
- Each release comes with a component list and checksums.
- Support in 1.0: macOS 14 and later, Apple Silicon. Intel comes after 1.0 and without the model.

## 15. Development process

The project moves in a daily cycle: a task with acceptance criteria → PR → CI → review by [Threadory](https://threadory.ai) → fixes → merge. Loop instructions: [`.agents/loop/`](../.agents/loop/); agent rules: [`AGENTS.md`](../AGENTS.md).

| Task class | Who does it | Note |
|---|---|---|
| Catalog profile | Agent | One profile per PR, with examples |
| Core: rules, activities, reports | Agent | Property-based tests and replay |
| UI | Agent | A browser scenario on a fixture database |
| Model prompts and registry | Agent | Measurement no worse than before |
| Collector, permissions, installation | Agent writes, a person checks on a Mac | `needs-mac` label |
| Architecture decision | A person approves | ADR in the same PR |

Work is started every day; nobody promises a merge every day.

## 16. Decision registry

Each decision is recorded as a separate ADR in `docs/adr/` before Stage 1 begins. ADR-0001, ADR-0002 and ADR-0008 are accepted. ADR-0004 is Proposed until Stage 7 settles the signing and notarization of the embedded executable. ADR-0003, ADR-0005 and ADR-0007 are Proposed until the Stage 0 exit; ADR-0006 is Proposed. Later decisions get the next number.

| # | Decision | What could change it |
|---|---|---|
| [ADR-0001](adr/0001-rust-tauri-web-ui.md) | Rust, Tauri, and a web UI, accepted | A later check shows that Accessibility bindings from Rust are unreliable or the UI looks unacceptable |
| [ADR-0002](adr/0002-metadata-not-screen.md) | Metadata collection, no screen recording, accepted | The measured cascade stays below the criterion because of activity only the screen can identify |
| ADR-0003 | Immutable raw spans, stored primary decisions, recomputable derived layers | A privacy requirement that the two actions in I2 cannot satisfy |
| [ADR-0004](adr/0004-model-in-llama-server.md) | The model in a separate `llama-server` process; signing check deferred to Stage 7 | Problems signing or notarizing the embedded executable |
| ADR-0005 | The catalog as data with mandatory examples | none |
| ADR-0006 | MCP over a stdio bridge and a Unix socket, three access levels | Clients that need only HTTP |
| ADR-0007 | Rules decide, the model suggests; decision order person → import → agent → rule → model | none |
| ADR-0008 | License of code and catalog: Apache-2.0, accepted | none |
| ADR-0009 | Catalog profile format: families, example checks and URL stripping | A profile needs something the format cannot express |
| ADR-0010 | Snapshot stream, span coalescing and the replay format | Stage 0 shows that the macOS collector cannot report the time since the last input |
| ADR-0011 | Several local models in a registry, a measured default, switching and download in the app | Keeping several entries measured costs more than the choice is worth |
| ADR-0012 | Privacy filter in the core, a private window flag, the exclusion list as data | Title stripping damages or misses real titles |
| ADR-0013 | A pause sends a gap; a run starts no earlier than the last position plus the monotonic time since | A collector clock cannot keep time across sleep |
| ADR-0014 | Browser addresses through Apple Events; by default a window of a known browser is withheld until known not to be private | People want titles from Safari or Firefox before their private windows can be detected |
| ADR-0015 | The Stage 1 CLI reads the database read-only and a status file written by the app | The socket of ADR-0006 serves the CLI |
| ADR-0016 | A run that would start over 24 hours ahead of the system clock starts in a new timeline; reads show the higher timeline | A clock correction of more than a day is common in practice |
| [ADR-0017](adr/0017-read-only-mcp-over-stdio.md) | A read-only MCP server over stdio before Stage 3, without approval, with an audit file | The Stage 3 bridge replaces it |
| [ADR-0018](adr/0018-entity-fallback.md) | `entity.fallback` is the entity id when a pattern matched but the template's fields were not captured | A pattern can match without capturing the template's fields (Telegram's title with no chat open), so it needs a constant id |
| [ADR-0019](adr/0019-ax-field-method.md) | The `ax_field` method reads one text from the Accessibility tree for an application the person turned it on for; stored as `method_field` | A search that reads the wrong text in the first application that uses it, or costs the application too much |
| [ADR-0020](adr/0020-app-names.md) | An app profile may require `app_names` besides its bundle ids; bundle ids made by ToDesktop must | Cursor and Grok Build report one bundle id, so the bundle id alone would give one the profile of the other |
| [ADR-0021](adr/0021-browser-opt-in.md) | A per-browser opt-in, saved in `browsers.json`, to record titles and addresses where private windows cannot be detected; off by default and applied to the running collector | A screen needs the choice to survive without the database, or recording needs a change that cannot be applied while running |
| [ADR-0022](adr/0022-entity-key.md) | The entity key is `source:kind:id`; the source is the family or id of an app profile, or the first host of a site profile (a wildcard entry without its `*.`); the id is trimmed and otherwise kept as is | A stored format: changing it re-keys stored decisions, and compaction deletes the titles needed to recompute it |
| [ADR-0023](adr/0023-rule-specificity.md) | Rule specificity is five counters (entity, location, title, application, negation) read from the condition; no `priority`; equal rank with different projects is a conflict; disabled rules and archived projects as stated there | A leaf moves to another class, or a person-only tie-breaker is wanted |

## 17. Risks and open questions

### Assumptions to verify

| Assumption | Consequence if wrong | Where verified |
|---|---|---|
| A small model assigns at least 80% of time to the right project | The main function of the product does not work | Stage 0 |
| Addresses and documents are read reliably for the 30 most common applications | Weak recognition, goal G4 at risk | Stage 0 |
| Accessibility bindings from Rust are sufficient | A Swift helper is needed | Stage 0 |
| The embedded `llama-server` passes signing and notarization | The way the model is launched changes | Stage 7 (deferred from Stage 0 by the maintainer on 2026-12-10, [ADR-0004](adr/0004-model-in-llama-server.md)) |
| The Timing export contains title, path, duration, and project together | No ready-made labels for measurement | Stage 0 |
| macOS runners are free and sufficient for an open-source repository | A dedicated Mac is needed in CI | Stage 0 |
| Microphone and camera usage is available without permissions | Meetings are detected only from the application and the calendar | Stage 5 |

Note on the macOS runner row: since 2026-12-08 GitHub-hosted macOS jobs often stay queued (cause open in #32). Trusted runs therefore build on the maintainer's Mac, see [CONTRIBUTING.md](../CONTRIBUTING.md#ci-on-the-maintainers-mac).

### Risks

| Risk | Mitigation |
|---|---|
| Scope: Timing has been developed for many years | A narrow 1.0, parity per the plan's table, no teams and no sync |
| The collector cannot be verified automatically | A thin collector, a Mac check by checklist, the `needs-mac` label |
| A data leak destroys trust | §11; a public threat model; the network is off by default |
| The model heats the laptop and eats memory | The cascade, analysis on demand, a separate process, a smaller model variant |
| macOS system updates break collection | Testing on betas, fast releases, fallback methods in the catalog |
| The catalog goes stale as applications change | Examples as tests, a coverage metric, easy contribution |

### Decided

- Name: Horarium.
- License: Apache-2.0 for code and catalog (ADR-0008, accepted).
- Hosting: GitHub.

### Still open

- Trademark search for the name.
- Apple Developer Program account (needed from Stage 7, when signed builds for other people begin).
- How stored primary decisions follow a catalog update that changes the entity key extracted from the same spans (§7). Settled together with the catalog format (ADR-0005).

## Sources

- Timing: [features](https://timingapp.com/features), [pricing](https://timingapp.com/pricing), [FAQ](https://timingapp.com/help/faq), [reports](https://timingapp.com/help/reports), [MCP](https://timingapp.com/help/mcp)
- [Dayflow](https://github.com/JerryZLiu/Dayflow), [ActivityWatch](https://activitywatch.net/)
- [axuielement](https://docs.rs/axuielement), [accessibility](https://docs.rs/crate/accessibility/latest/source/src/attribute.rs), [focus-tracker](https://docs.rs/crate/focus-tracker/1.1.0/source/src/macos/utils.rs)
- [llama.cpp: grammars and JSON schemas](https://raw.github.com/ggerganov/llama.cpp/master/./grammars/README.md)
- Tauri 2: [signing, notarization, updates](https://dev.to/tomtomdu73/ship-your-tauri-v2-app-like-a-pro-code-signing-for-macos-and-windows-part-12-3o9n), [menu bar app](https://dev.to/hiyoyok/complete-guide-to-building-a-macos-menu-bar-app-with-tauri-v2-aji)
- [Apple Foundation Models](https://developer.apple.com/foundation-models-framework/)
- [Mozilla: tab URL unavailable through AppleScript](https://bugzilla.mozilla.org/show_bug.cgi?id=125419)
- Accessibility permission in CI: [enigo](https://github.com/enigo-rs/enigo/issues/141), [setup-a11y](https://github.com/xa11y/setup-a11y)
- Small model reviews: [promptquorum](https://www.promptquorum.com/local-llms/small-local-llm-models), [ertas.ai](https://www.ertas.ai/best/best-small-llm-for-local-deployment)
