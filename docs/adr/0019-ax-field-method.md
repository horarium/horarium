# ADR-0019: The `ax_field` method: a text from the window's Accessibility tree

- Status: Proposed
- Date: 2026-12-17

Protects invariants **I2**, **I5** and **I8** ([architecture §2](../architecture.md#2-principles)). Settles [issue #165](https://github.com/horarium/horarium/issues/165).

## Context

Paseo (`sh.paseo.desktop`, an Electron application) titles a window with the session only. The project that the session belongs to is shown in the header of the window, next to the session name, and is not in the title, so a title pattern cannot tell two sessions of different projects apart, and a rule on titles would need a new rule for every session. The Stage 0 probe of the window ([issue #163](https://github.com/horarium/horarium/issues/163)) found that the front window exposes the full web tree (about 3 900 elements, depth about 70), that the session title is an `AXStaticText` in the header strip, and that exactly one `AXStaticText` in the same top strip, outside the sidebar, equals the project name. A walk of the whole tree takes about 0.6 s.

[ADR-0005](0005-catalog-as-data.md) already foresees this: a method that reads more than the title is implemented in code, the profile only names it, naming it does not turn it on, and the person enables it for each application. Until now no format slot, no carrier from collector to storage and no switch existed. Three facts about the code shaped the decision:

- Nothing loads profiles at run time yet: the app builds `Catalog::default()` (`apps/desktop/src-tauri/src/recording.rs`). Only tests read `catalog/apps/`.
- Entity extraction (`AppProfile::extract`) runs on a title string. A value read from the Accessibility tree at collection time is not in the title, and I2 says raw spans are what a rebuild starts from, so the value must be stored with the span or a rebuild could not reproduce the entity.
- The privacy filter runs between the collector and the coalescer. Anything new that carries window text goes through it.

## Decision

**One method, `ax_field`.** Where it can read, `collector-macos` walks the window's Accessibility tree once, depth-first in document order, but only through the strip at the top of the window: an element whose `AXFrame` lies entirely outside the window, or entirely below the window's top plus `band` points (a profile parameter), is skipped together with everything inside it. An element without a frame, or with a frame of no area, is descended into. Among the `AXStaticText` elements in the strip whose value equals the window title, the *anchor* is the one with the smallest `y`, then the smallest `x`; document order decides only a tie of both. The field is the nearest `AXStaticText` to the right of the anchor on the same row: its left edge at or after the anchor's right edge, its vertical centre within 4 points of the anchor's, inside the ancestor `ancestor_levels` levels above the anchor, not empty after the direction marks of a title are removed, and different from the anchor. The search never uses an index path: the tree has dozens of nested groups that change with the layout. The walk has to finish to know which anchor is nearest the top, so a walk cut short by the budget finds nothing, even if it already met a candidate.

Why geometry and not document order (measured on the maintainer's Mac on 2026-12-17, Paseo, see [Measurements](#measurements-2026-12-17)): with the sidebar open, the first element equal to the title in document order is the session list entry (about index 1 115 of 3 693), followed by a one-letter text, and the header is at about 2 583, past the budget. The first version of this method took the first anchor in document order and read the next text after it; it recorded no field in 10 of 12 Paseo spans and a wrong one in the other 2. Two alternatives were measured and rejected: a reverse document order walk finds the last occurrence of the title first (a body element, the wrong one) after 1 056 elements; "the next static text after the anchor" picks texts below the header in the body. In the header the title and the project are on one row (title at y = 9, x = 116, 242 by 17 points; project at y = 9, x = 365), and only one static text in the window equals a project name.

**Budget.** A search visits at most 1 500 elements and runs at most 50 ms before it visits the next element, and asks at most 200 children of one element. Over budget the field is missing, not an error, and the window is recorded without it. Each element costs a role request and a frame request (about 40 µs more per element than the role alone), and a value request for a static text. Measured with the sidebar collapsed: bands of 100, 150 and 200 points all reach the header anchor after 66 elements in 7 to 10 ms, and no other anchor is visited first. One request to a busy application can still wait for the Accessibility timeout (250 ms), so a search can run longer than its limit by one request.

**When it runs.** On the Accessibility thread of the sampler, after the title and document of a window that is not a browser window. The result is kept for the window and title it was read for, so a window is searched once for each title and never on a heartbeat. A search that found nothing is repeated for the same window and title after 2 s, 5 s, 15 s and 60 s (measured from each miss, on the sampler's monotonic clock), and then not again until the title changes. A fixed count of repeats on consecutive samples was not enough: on the Mac a span recorded right after Horarium started kept no field for 147 s although the header was already in the tree, and only a restart of Horarium fixed it. A browser window is never searched: the browser arms of the sampler settle whether the window is private first ([ADR-0014](0014-browser-addresses-and-private-windows.md)), and a window that is withheld or private is not read at all. A search that ends after the title of the window changed is dropped.

**Electron.** Paseo does not need `AXManualAccessibility`: cold-started and in front, its application element had `AXManualAccessibility` and `AXEnhancedUserInterface` both 0, and the web tree was there at once (one `AXWebArea`, 1 173 elements, a full walk in 70 to 90 ms, stable over 4 reads). The collector therefore sets `AXManualAccessibility` to true only as a fallback: when a search of an application the person turned the method on for walked the strip completely and met no `AXWebArea`, once for each process. A search cut short by the budget, or one that met a web area and still found nothing, does not set it. Setting it asks the application to build its web tree, which costs the application CPU; this is one reason the person opts in per application.

**Opt-in per application.** The method is off. The person turns it on in `settings.json` next to the database: `{"ax_field": ["sh.paseo.desktop"]}`, bundle identifiers compared without regard to case. The file has the same protection as the exclusion list (a regular file, mode 600 or stricter, not a link, at most 64 KiB), but a failure goes the other way: an unusable file turns every method off and recording goes on, because the file can only make the app read more. The effective set is the listed applications whose built-in profile names the method and that are not excluded. An entry left out says why. A settings screen replaces the file later. The status file lists the applications the method is on for and the problems, and `horarium doctor` prints both. Both fields are optional in the file, so the status file keeps version 1 and an older reader ignores them.

**Carrier.** `Snapshot`, `Content` and the `raw_span` table get one optional text, `method_field`. It is the value the method read, as a title is, and it is untrusted (I8). The profile names the field, so the collector and the store never need a name; a stored value is not self-describing, so a profile that changes its method for the same application changes what the old value means. Consequences, all in this change:

- The replay format becomes **version 3** with an optional `method_field` on a snapshot; version 2 is no longer read, and the fixtures were migrated in the same commit ([`docs/formats/replay.md`](../formats/replay.md)).
- The database schema becomes **version 3**: `ALTER TABLE raw_span ADD COLUMN method_field TEXT`, null for every earlier row and for every span without an application. A range deletion copies it into the part of a span that stays.
- The coalescer treats a different `method_field` as a different observation, so a change closes the span.
- The collector keeps the text without direction marks and at most 256 characters; a longer text is not a name and the field is missing.
- The privacy filter clears it for a locked or sleeping session and scrubs it like the title: an excluded host in it withholds the whole snapshot. A private window or an excluded application is already a gap. The search itself cannot see a title-host exclusion, which only the core knows, so there the walk happens and the value is dropped with the snapshot.
- Rebuilds (I2, I3) read the stored value and the profile. A later change of `ancestor_levels` or `band` cannot reach the past. Retention compaction does not exist yet; when it does, it must cover this column like the title.

**Profile format** (an amendment to [ADR-0009](0009-catalog-profile-format.md)). An app profile may have

```yaml
method: { name: ax_field, field: project, ancestor_levels: '12', band: '150' }
```

`name` is from a closed set (today `ax_field`); an unknown name or parameter is a load error. `field` is the name the text goes by: `entity.from` may use it as a placeholder, and it must not also be a named group of a pattern (the loader rejects the profile, because the method would silently replace the capture). `ancestor_levels` is a whole number from 1 to 32 and `band` a height in points from 1 to 1000, both required and written in quotes because the format has no unquoted numbers: plain digits without a sign or a leading zero, in the loader as in the schema. A member of a family does not inherit `method`: consent is per application. An example may carry `method_value`, the text the method read, and then needs a profile with a `method`; a negative example (`app_name`, [ADR-0020](0020-app-names.md)) may not carry it; the example passes when the fields, the method's field included, equal `expect`. The method value becomes a field only when a pattern matched, so a title the profile does not recognize stays without fields. `AppProfile::extract` keeps its signature; `extract_with(title, value)` adds the value. Because nothing loads profiles at run time yet, the profiles that name a method are embedded (`built_in_methods`), and a test checks that every profile in `catalog/apps/` that names one is listed. The recorder's catalog stays empty, so the privacy filter does not change.

**Paseo.** `catalog/apps/paseo.yaml`: the title is the session; the project comes from the method with `band: '150'` (the header row is at 9 points from the top); the entity is `<project> / <session>`. There is no `entity.fallback`: a constant would make every session of every project one entity. With the method off, which is the default, a window yields the session and no entity.

**Privacy.** Only the one text is kept; nothing else from the tree is stored, logged or sent. The text is data: never executed, never rendered as HTML, never treated as an instruction (I8).

## Consequences

- Paseo windows can be told apart by project once the person opts in, with no new rule per session.
- A new method needs code in `collector-macos`, a name in the loader and an ADR amendment; profiles stay data (I5).
- Two public formats change (replay, database schema) and one catalog field is added, so an older Horarium rejects a version 3 recording and reports a version 3 database as newer than it supports.
- The field is not shown anywhere yet: the command line, MCP and the Today list read titles and applications. Showing it is a follow-up. The Mac check reads it with `sqlite3`.
- The search touches another application's tree and, as a fallback, changes its behavior with `AXManualAccessibility`. That is the reason for the per-application opt-in and for the budget.
- Open: the sidebar-open layout has not been measured with the strip walk. A session list entry with the title sits lower than the header, so the anchor rule does not pick it, but whether the strip walk over a 3 700-element tree fits in the budget is the first step of the next Mac check.
- A header that wraps or moves the project below the title would give no field rather than a wrong one, because the field must be on the anchor's row.
- Open: the exclusion list the app uses is the built-in one ([issue #108](https://github.com/horarium/horarium/issues/108)); an application the person excludes in their own file is left out of the effective set only after that issue is done.

## Measurements (2026-12-17)

From the Mac check of the first version (PR [#166](https://github.com/horarium/horarium/pull/166)), Paseo with the sidebar collapsed unless noted:

- The window title occurs 3 times (4 with the sidebar open). Header: document index 66, depth 55, y = 9, x = 116, 242 by 17 points, the smallest `y`; the project is the static text at index +3 (y = 9, x = 365, 65 by 17). Body: index 97 (y = 36, x = 0) and index 119 (y = 45, x = 32); the texts after them are 40 characters long and not a project.
- Strip walk (frame pruning, H = 100, 150, 200 points): the header anchor after 66 elements in 7 to 10 ms; no other anchor first.
- Cost of the frame: role only 0.078 s for 1 174 elements, role and frame 0.125 s.
- Reverse document order: the first anchor found is index 119 (wrong), after 1 056 elements in 71 ms.
- Sidebar open (about 3 693 elements): the first title in document order is in the session list (about index 1 115) and is followed by a one-letter text; the header is at about 2 583; a full walk takes about 0.22 s; the 1 500-element / 50 ms budget ends before the header.
- First run of the first version: 12 Paseo spans over 7 minutes, the field empty in 10; the other 2 values (11 and 22 characters) were not a project name and could not be reproduced later, so their anchor and element are unknown. A span recorded right after Horarium started (147 s) had no field although the tree already held the header.
- Cold start: flags 0, web tree present at once, 1 173 elements, walk 70 to 90 ms.
- CPU over 30 s with the method on / off: Paseo 4.71 / 4.36 s, Horarium 0.25 / 0.25 s.

## Alternatives considered

- **A synthetic part of `window_title`.** It changes the meaning of a field of a public format, both halves are untrusted so any separator is ambiguous, and the mistake would be permanent in the raw data and shown as the title in the CLI, MCP and the window.
- **A map of named fields on a snapshot.** One profile names one method that returns one value, so the profile supplies the name and a map would carry names nobody reads. A second value is a later format change.
- **Walking the whole tree on every sample.** 0.6 s for each sample blows the one-second tick and the 1 % CPU target of check P1.
- **Index paths into the tree.** The layout changes them.
- **The first anchor in document order, then the next static text.** The first version; it reads the sidebar entry or a body text (see the measurements).
- **Reverse document order.** Measured: it finds a body occurrence of the title first.
- **Asking Paseo's daemon.** A session can live on a remote daemon, so it needs network access and credentials, which crosses the local-only boundary (I1).
- **Asking upstream to put the project in the window title.** It would need only a plain profile. It is not ours to change and does not rule this out; if it happens, the profile drops its `method`.
- **An environment variable for the opt-in.** A login-launched menu bar app does not get the shell environment.
- **Refusing to record when the settings file is unusable**, as for the exclusion list. That rule protects what the person excluded; this file can only add a read.
