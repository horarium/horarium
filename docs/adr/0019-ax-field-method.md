# ADR-0019: The `ax_field` method: a text from the window's Accessibility tree

- Status: Proposed
- Date: 2026-12-17

Protects invariants **I2**, **I5** and **I8** ([architecture §2](../architecture.md#2-principles)). Settles [issue #165](https://github.com/horarium/horarium/issues/165).

## Context

Paseo (`sh.paseo.desktop`, an Electron application) titles a window with the label of the active tab, a session. The project that the session belongs to is shown in the header row above the tabs, to the right of the header's own text, and is not in the title. The header text is another text than the window title, although it may equal it. So a title pattern cannot tell two sessions of different projects apart, and a rule on titles would need a new rule for every session. The Stage 0 probe of the window ([issue #163](https://github.com/horarium/horarium/issues/163)) found that the front window exposes the full web tree (about 3 900 elements, depth about 70), that the session title is an `AXStaticText` in the top strip of the window (later found to be the tab label, not the header: see [Measurements (2026-12-23)](#measurements-2026-12-23)), and that exactly one `AXStaticText` in the same strip, outside the sidebar, equals the project name. A walk of the whole tree takes about 0.6 s.

[ADR-0005](0005-catalog-as-data.md) already foresees this: a method that reads more than the title is implemented in code, the profile only names it, naming it does not turn it on, and the person enables it for each application. Until now no format slot, no carrier from collector to storage and no switch existed. Three facts about the code shaped the decision:

- Nothing loads profiles at run time yet: the app builds `Catalog::default()` (`apps/desktop/src-tauri/src/recording.rs`). Only tests read `catalog/apps/`.
- Entity extraction (`AppProfile::extract`) runs on a title string. A value read from the Accessibility tree at collection time is not in the title, and I2 says raw spans are what a rebuild starts from, so the value must be stored with the span or a rebuild could not reproduce the entity.
- The privacy filter runs between the collector and the coalescer. Anything new that carries window text goes through it.

## Decision

**One method, `ax_field`.** Where it can read, `collector-macos` walks the window's Accessibility tree once, depth-first in document order, but only through the strip at the top of the window, `band` points high (a profile parameter). The rule:

1. The *anchor* is the `AXStaticText` in the strip whose value equals the window title, the one with the smallest `y`, then the smallest `x`; document order decides only a tie of both. Without one there is no field.
2. The *pane* is the ancestor `ancestor_levels` levels above the anchor.
3. The *header row* is the topmost row of non-empty static texts inside the pane, within the strip. Texts whose vertical centres are within 4 points of the topmost one are on that row. `L` is the leftmost text of the row and `F` the nearest one to the right of `L`.
4. `F` is the field only if it starts from 0 to `max_gap` points after `L` ends (a profile parameter), differs from the window title, and has at most 256 characters; and if the anchor is on the header row, the anchor must be `L`. Otherwise the field is missing. No other text is tried: a wrong value is worse than none.

A text is taken without the direction marks of a title. The search never uses an index path: the tree has dozens of nested groups that change with the layout. The walk has to finish to know which texts are topmost, so a walk cut short by the budget finds nothing, even if it already met a candidate.

**Pruning.** An element whose `AXFrame` starts at or below the bottom of the strip is skipped together with everything inside it, whatever its area: a long list keeps rows without height far below the window's top, and walking them used up the budget. An element with an area that lies outside the window is skipped too. An element without a frame, and one without area inside the strip, is descended into.

Why the pane's header row and not the title's row (measured on the maintainer's Mac on 2026-12-23, see [Measurements](#measurements-2026-12-23)): the window title is only in the tab row. A search for a text to the right of the title, on its row, finds nothing there, and from the tab's button label it would at best reach the next tab.

**Budget.** A search visits at most 1 500 elements and runs at most 100 ms before it visits the next element, and asks at most 200 children of one element; the rest are not seen. Over budget the field is missing, not an error, and the window is recorded without it; but a text found earlier for the same window and title stays for one more search (see *When it runs*). Each element costs one request for its role and frame together; one that is not skipped costs a second one for its children, and a static text in the strip a third for its value. The time is checked before each element, and a request to a busy application can wait for the Accessibility timeout (250 ms), so a search can run longer than its limit by the requests of one element, three at most.

**When it runs.** On the Accessibility thread of the sampler, after the title and document of a window that is not a browser window. The last result is kept with its window and title, so a window is searched when its title changes; going back to an earlier title searches again. A text that was found is read again every 30 s while the window and title stay the same, measured from the last search on the sampler's monotonic clock and checked on the sampler's tick, never on every heartbeat, because two sessions in different projects can have the same title ([issue #205](https://github.com/horarium/horarium/issues/205)). The new search has the same budget. The same text changes nothing. Another text replaces the old one from that sample on. A search that finds no field keeps the old text once and is repeated after 2 s: a walk cut short by the budget says nothing about the window, and an Accessibility request that timed out looks like a walk that finished. A second one in a row that finds no field drops the text, because the window no longer shows it; this holds when both were cut short by the budget too, so that a window always over budget does not keep a text it may no longer show. After a drop the window is searched as after any miss, and after the last delay every 30 s, because this title has given a field before. A search that found nothing is repeated for the same window and title after 2 s, 5 s, 15 s and 60 s (measured from each miss, on the sampler's monotonic clock), and then, for a title that never gave a field, not again until the title changes. A fixed count of repeats on consecutive samples was not enough: on the Mac a span recorded right after Horarium started kept no field for 147 s although the header was already in the tree, and only a restart of Horarium fixed it. A browser window is never searched: the browser arms of the sampler settle whether the window is private first ([ADR-0014](0014-browser-addresses-and-private-windows.md)), and a window that is withheld or private is not read at all. A search that ends after the title of the window changed is dropped and forgotten, because its text may belong to the other tab. If the title cannot be read again after a search, its text counts as a miss, except a text already confirmed for this window and title, which stays whether it was read again (equal) or kept after a search that found no field.

**Electron.** Paseo does not need `AXManualAccessibility`: cold-started and in front, its application element had `AXManualAccessibility` and `AXEnhancedUserInterface` both 0, and the web tree was there at once (one `AXWebArea`, 1 173 elements, a full walk in 70 to 90 ms, stable over 4 reads). The collector therefore sets `AXManualAccessibility` to true only as a fallback: when a search of an application the person turned the method on for walked the strip completely and met no `AXWebArea`, once for each process. An `AXWebArea` that starts below the strip counts if its frame has an area inside the window, although nothing inside it is searched; one below the window, or nested inside a container that is itself below the strip, is not seen, because the walk does not descend into what it skips (descending would cost the walk the whole window, which the strip exists to avoid). In that case the fallback may run for an application that already has a web tree, once for each process. A search cut short by the budget, or one that met a web area and still found nothing, does not set it. Setting it asks the application to build its web tree, which costs the application CPU; this is one reason the person opts in per application.

**Opt-in per application.** The method is off. The person turns it on in `settings.json` next to the database: `{"ax_field": ["sh.paseo.desktop"]}`, bundle identifiers compared without regard to case. The app reads the file when it starts; an edit takes effect at the next start. The file has the same protection as the exclusion list (a regular file, mode 600 or stricter, not a link, at most 64 KiB), but a failure goes the other way: an unusable file turns every method off and recording goes on, because the file can only make the app read more. The effective set is the listed applications whose built-in profile names the method and that are not excluded. An entry left out says why. A settings screen replaces the file later. The status file lists the applications the method is on for and the problems, and `horarium doctor` prints both while the file is fresh. Both fields are optional in the file, so the status file keeps version 2 ([ADR-0021](0021-browser-opt-in.md)) and an older reader ignores them.

**Carrier.** `Snapshot`, `Content` and the `raw_span` table get one optional text, `method_field`. It is the value the method read, as a title is, and it is untrusted (I8). The profile names the field, so the collector and the store never need a name; a stored value is not self-describing, so a profile that changes its method for the same application changes what the old value means. Consequences, all in this change:

- The replay format becomes **version 3** with an optional `method_field` on a snapshot; version 2 is no longer read, and the fixtures were migrated in the same commit ([`docs/formats/replay.md`](../formats/replay.md)).
- The database schema becomes **version 3**: `ALTER TABLE raw_span ADD COLUMN method_field TEXT`, null for every earlier row and for every span without an application. A range deletion copies it into the part of a span that stays.
- The coalescer treats a different `method_field` as a different observation, so a change closes the span.
- The collector keeps the text without direction marks and at most 256 characters; a longer text is not a name and the field is missing.
- The privacy filter clears it for a locked or sleeping session and scrubs it like the title: an excluded host in it withholds the whole snapshot. A private window or an excluded application is already a gap. The search itself cannot see a title-host exclusion, which only the core knows, so there the walk happens and the value is dropped with the snapshot.
- Rebuilds (I2, I3) read the stored value and the profile. A later change of `ancestor_levels`, `band` or `max_gap` cannot reach the past. Retention compaction does not exist yet; when it does, it must cover this column like the title.

**Profile format** (an amendment to [ADR-0009](0009-catalog-profile-format.md)). An app profile may have

```yaml
method: { name: ax_field, field: project, ancestor_levels: '16', band: '64', max_gap: '16' }
```

`name` is from a closed set (today `ax_field`); an unknown name or parameter is a load error. `field` is the name the text goes by: `entity.from` may use it as a placeholder, and it must not also be a named group of a pattern (the loader rejects the profile, because the method would silently replace the capture). `ancestor_levels` is a whole number from 1 to 32, `band` a height in points from 1 to 1000 and `max_gap` a width in points from 1 to 64, all required and written in quotes because the format has no unquoted numbers: plain digits without a sign or a leading zero, in the loader as in the schema. A member of a family does not inherit `method`: consent is per application. A profile must not have both `method` and `app_names`: the opt-in lists bundle identifiers, and `app_names` exists because several applications can share one id ([ADR-0020](0020-app-names.md)), so turning the method on for that id would walk the Accessibility tree of every application that reports it. Consent is therefore per bundle id until the opt-in also carries the application name; the loader and the schema both reject the combination. An example may carry `method_value`, the text the method read, and then needs a profile with a `method`; a negative example (`app_name`, [ADR-0020](0020-app-names.md)) may not carry it; the example passes when the fields, the method's field included, equal `expect`. The method value becomes a field only when a pattern matched, so a title the profile does not recognize stays without fields. `AppProfile::extract` keeps its signature; `extract_with(title, value)` adds the value. Because nothing loads profiles at run time yet, the profiles that name a method are embedded (`built_in_methods`), and a test checks that every profile in `catalog/apps/` that names one is listed. The recorder's catalog stays empty, so the privacy filter does not change.

**Paseo.** `catalog/apps/paseo.yaml`: the title is the session; the project comes from the method with `ancestor_levels: '16'` (the main pane, above the tab label), `band: '64'` (the header row is at 9 points from the top, the tab labels at 36 and 45) and `max_gap: '16'` (measured: 8 points); the entity is `<project> / <session>`. There is no `entity.fallback`: a constant would make every session of every project one entity. With the method off, which is the default, a window yields the session and no entity.

**Privacy.** Only the one text is kept; nothing else from the tree is stored, logged or sent. The text is data: never executed, never rendered as HTML, never treated as an instruction (I8).

## Consequences

- Paseo windows can be told apart by project once the person opts in, with no new rule per session.
- A new method needs code in `collector-macos`, a name in the loader and an ADR amendment; profiles stay data (I5).
- Two public formats change (replay, database schema) and one catalog field is added, so an older Horarium rejects a version 3 recording and reports a version 3 database as newer than it supports.
- The field is not shown anywhere yet: the command line, MCP and the Today list read titles and applications. Showing it is a follow-up. The Mac check reads it with `sqlite3`.
- The search touches another application's tree and, as a fallback, changes its behavior with `AXManualAccessibility`. That is the reason for the per-application opt-in and for the budget.
- A header that wraps or moves the project below its text gives no field, because the field must be on the header row.
- Not guarded: with no project shown, a badge right beside the header text is read as the project; and a banner row above the header becomes the header row, so a second text on it that is close enough is read instead. Both are to be looked for in the Mac check.
- After moving straight from one session to another with the same title in a different project, up to 30 s and one sample (about 32 s when a search that finds no field comes in between) are recorded with the first project. That span is not corrected afterwards (I2); the next one carries the new project. The same holds when the header changes under an unchanged title. Settles [issue #205](https://github.com/horarium/horarium/issues/205).
- While an application with the method on is in front under a title that has given a field, its tree is searched again every 30 s: normally at most 100 ms in 30 s, 0.33 % of one core, shared with the application; a search can overrun its limit by the requests of one element (see Budget), and one that finds no field is repeated after 2 s, so the worst case in a cycle is several times that. To be checked against the 1 % target of check P1 on the Mac, with the sidebar open; if it is over, the interval becomes 60 s.
- A sample waits for the Accessibility thread at most 1.2 s. In an application that answers slowly, a sample taken while a text is read again can go without the field although the text is still known; the next sample carries it again.
- A header that is hidden for a while (a dialog, a narrow window) now loses the field for that time, where the last text used to stay. It can stay missing for up to 60 s after the header is back, until the next search of the backoff.
- Open: the rule has not run on a Mac. With the sidebar open the header was far past the node budget under the old pruning; whether the new pruning brings it within the budget is for the next Mac check.
- An application on the exclusion list, built-in or the person's own, is left out of the effective set, so its tree is never read. If the person's list cannot be used, no method is on.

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

## Measurements (2026-12-23)

From a probe run (`--example ax_tree`, `main` at `ac75eef`) against the running Paseo, window `0,39 1800x1071`, two dumps in each state, without `AXManualAccessibility` (one `AXWebArea`, no failed reads). Coordinates are screen points; lengths are in characters.

| | Sidebar open | Sidebar collapsed |
|---|---|---|
| Elements in the tree | 3 355 to 3 356 | 1 113 |
| Time of a full dump | 555 to 628 ms | 201 to 203 ms |
| Static texts in the top 150 points equal to the window title (60) | `320,75 429x17` and `352,84 122x17`, both in the tab row | `0,75 429x17` and `32,84 122x17` |
| Header text (37, not the title) | `332,48 264x17` | `116,48 264x17` |
| The project name | `604,48 36x17` | `388,48 36x17` |
| Header text to project name: rows, gap | same row, 8 points | same row, 8 points |
| Nearest common ancestor of the header text and the project name | 3 levels above the project name's text | same |
| Elements visited by the walk of the previous version (150-point strip) | 2 423 of 3 355 | 734 of 1 113 |
| Visit number of the header text / the project name | 1 831 / 1 834 | 66 / 69 |

- The common ancestor of the tab row and the header is at depth 46 and the first title text at depth 52, so the pane is well above both at 16 levels (depth 36).
- The previous version found no field in either state: its anchor was the tab label, with no static text to its right on that row. From the tab's button label the nearest text to the right is the next tab.
- With the sidebar open the sidebar is walked first. 1 663 of its elements have no height and are far below the window's top; they were not pruned, and the 1 500-element budget ended in the sidebar. A budget of 50 ms would not have been enough either: about 400 ms with the sidebar open and 130 ms collapsed, extrapolated from the full dump, which reads more of each element than the search does.

## Alternatives considered

- **Documenting the stale text as a known limit.** The value is wrong, not missing, raw spans keep it (I2), and the wrong time has no bound.
- **Reading again on every heartbeat (2.5 s).** With the walk times of 2026-12-23 (10 to 23 ms collapsed, 59 to 72 ms with the sidebar open, taken from the probe) that is up to 2.9 % of one core with the sidebar open, past the 1 % target.
- **Reading again only when the application comes to the front.** Moving between sessions happens inside the application, so the front application never changes. The 30 s timer already covers a return after a longer absence.
- **Keeping the old text for good when a search finds no field.** The stored value would be a text the window no longer shows. Dropping it at the first miss was also rejected: a timed-out request cannot be told from a finished walk.
- **A synthetic part of `window_title`.** It changes the meaning of a field of a public format, both halves are untrusted so any separator is ambiguous, and the mistake would be permanent in the raw data and shown as the title in the CLI, MCP and the window.
- **A map of named fields on a snapshot.** One profile names one method that returns one value, so the profile supplies the name and a map would carry names nobody reads. A second value is a later format change.
- **Walking the whole tree on every sample.** 0.6 s for each sample blows the one-second tick and the 1 % CPU target of check P1.
- **Index paths into the tree.** The layout changes them.
- **The first anchor in document order, then the next static text.** The first version; it reads the sidebar entry or a body text (see the measurements of 2026-12-17).
- **The text to the right of the title on the title's row.** The previous version. The title is in the tab row, not in the header, so it found nothing.
- **The Nth text of a row.** It depends on how many texts come before, which changes with what the application shows.
- **Hit-testing a point of the window.** The position of the project moves with the sidebar and the length of the header text, and whatever covers the point would be read.
- **Reverse document order.** Measured: it finds a body occurrence of the title first.
- **Asking Paseo's daemon.** A session can live on a remote daemon, so it needs network access and credentials, which crosses the local-only boundary (I1).
- **Asking upstream to put the project in the window title.** It would need only a plain profile. It is not ours to change and does not rule this out; if it happens, the profile drops its `method`.
- **An environment variable for the opt-in.** A login-launched menu bar app does not get the shell environment.
- **Refusing to record when the settings file is unusable**, as for the exclusion list. That rule protects what the person excluded; this file can only add a read.
