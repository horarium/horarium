# Stage 0, check P1: collection

Question: do Rust bindings to Accessibility and Apple Events read the window title, the document and the address of the active tab in the applications the maintainer uses, within the CPU budget? Criterion ([roadmap](../roadmap.md#stage-0-feasibility-checks)): a title for all; an address for Safari, Chrome, Arc and Firefox; load within target.

Status: **done** (runs on 2026-12-10). Safari and Arc were not tried: the maintainer does not use them, so they are left for a later check. The runs used the [probe](../../crates/collector-macos/README.md).

Write application names and yes/no answers only. This repository is public: do not copy titles, paths or addresses from the output, here or in the Notes column, because they are real activity data. Close private browser windows before running the probe.

## Setup

| | |
|---|---|
| Date | 2026-12-10 |
| macOS version | |
| Mac model and chip | MacBook Pro, Apple Silicon |
| Probe commit | `0816f92` |

## Applications

The 30 most used. With the probe running, bring each one to the front with a window that shows a document or a page, keep it there for a few seconds, then switch back to the terminal and find in the scrollback the latest line with that application's `app_name` (the newest lines describe the terminal) and copy its `bundle_id` into the table. If no such line appears, note it: the probe did not follow the switch. In that line, `yes` means `window_title`, `document_path` or `url` is not null, and `no` means it is null; if it is null and `errors` is not empty, write `partial` and the error code (not the text) in Notes. Use `n/a` when the application has no such thing. Replace or add rows as needed.

| # | Application | Bundle id | Title | Document path | URL | Notes |
|---|---|---|---|---|---|---|
| 1 | Safari | `com.apple.Safari` | not tried | not tried | not tried | Not used by the maintainer |
| 2 | Google Chrome | `com.google.Chrome` | yes | yes (the page URL) | yes | `AXDocument` already carries the URL, so Accessibility alone gives it. Apple Events returned `-1712` while the Automation dialog was open. Titles end with the profile name. 2 of 30 samples hit `-25204` just after a switch |
| 3 | Arc | `company.thebrowser.Browser` | not tried | not tried | not tried | Not used by the maintainer |
| 4 | Firefox | `org.mozilla.firefox` | yes | no | yes | The URL comes from the Accessibility tree in 78% of samples; the rest are pages without an address bar value (new tab and the like), reported as `no page address in the Accessibility tree`. `-25204` and `-25212` occasionally after a switch |
| 5 | Terminal | `com.apple.Terminal` | yes | yes (current directory) | n/a | The directory identifies the project |
| 6 | Finder | `com.apple.finder` | yes | no | n/a | The title is the folder name only. `-25204` once, just after a switch |
| 7 | Microsoft Word | `com.microsoft.Word` | yes | yes | n/a | `-25204` once, just after a switch |
| 8 | Slack | `com.tinyspeck.slackmacgap` | yes | no | n/a | The title names the channel or person and the workspace |
| 9 | Telegram | `com.tdesktop.Telegram` | yes | no | n/a | The title names the chat; it contains Unicode direction marks (U+200E, U+2068, U+2069) that need stripping |
| 10 | WhatsApp | `net.whatsapp.WhatsApp` | partial | no | n/a | The title is the app name only, not the chat. `-25204` once |
| 11 | Claude | `com.anthropic.claudefordesktop` | partial | no | n/a | The title is the app name only, not the conversation. `-25204` once |
| 12 | Calendar | `com.apple.iCal` | partial | no | n/a | The title is the app name only |
| 13 | Paseo | `sh.paseo.desktop` | yes | no | n/a | The title names the open session |
| 14 | Visual Studio Code | `com.microsoft.VSCode` | yes | partial | n/a | The title is `file — workspace`, which identifies the project. `AXDocument` is set only rarely (2 of 17 samples) |
| 15 | Cursor | `com.todesktop.230313mzl4w4u92` | partial | no | n/a | The windows tried had a short generic title, without file or workspace. Another app (Grok Build) reported the same bundle id, so `bundle_id` alone does not identify a ToDesktop app; the app name is needed too |
| 16 | Grok Build | `com.todesktop.230313mzl4w4u92` | partial | no | n/a | Same bundle id as Cursor; short generic title |
| 17 | cursor-update-supervisor | none | yes | no | n/a | A helper process with no bundle id briefly became the frontmost app; the collector should attribute or ignore such helpers |
| 18 | | | | | | |
| 19 | | | | | | |
| 20 | | | | | | |
| 21 | | | | | | |
| 22 | | | | | | |
| 23 | | | | | | |
| 24 | | | | | | |
| 25 | | | | | | |
| 26 | | | | | | |
| 27 | | | | | | |
| 28 | | | | | | |
| 29 | | | | | | |
| 30 | | | | | | |

## CPU

From the ten-minute run described in the [probe's README](../../crates/collector-macos/README.md#run-it).

| Run | Mostly in front | real, s | user, s | sys, s | Load, % of one core |
|---|---|---|---|---|---|
| 1 | an Electron-style desktop app (85% of samples) | 484.84 | 0.41 | 0.39 | 0.17 |
| 2 (a browser in front) | not run | | | | |

Target: under 1% of one core on average. One sample can take up to about two seconds when a browser is slow to answer (see the [probe's README](../../crates/collector-macos/README.md#what-the-probe-prints)); the probe then samples less often, which lowers the load figure a little rather than raising it.

## Result

- Title for all applications: yes for every application tried. WhatsApp, Claude and Calendar give only the app name, so their activity needs another source or stays at the app level.
- Address in Safari, Chrome, Arc, Firefox: Chrome yes (also through Accessibility alone), Firefox yes through the Accessibility tree in 78% of samples. Safari and Arc not tried (not used by the maintainer).
- Load within target: yes. 0.17% of one core over 8 minutes (target under 1%); 34 MB maximum resident set, 19 MB peak footprint. The run was stopped with Ctrl-C at 485 s instead of the full 600 s.
- Application switches: followed on every switch, including the `NSWorkspace` path that could not be tested off a Mac.
- Accessibility granted while the probe runs takes effect at once, without a restart.
- `AXError -25204` (cannot complete) appears on the first sample after a switch in about one switch of three; the next sample succeeds. The collector should retry once rather than record a gap.
- Window titles can contain full URLs with query strings (seen in Chrome). URL stripping must apply to titles too, not only to the `url` field.
- Conclusion (Rust bindings are enough, or a Swift helper is needed): **the Rust bindings are enough**; no Swift helper is needed. Safari and Arc should be checked when a tester uses them.

## Follow-up

- Safari private windows cannot be detected: its scripting dictionary has no property for it, and no other reliable signal is known. By default the collector records only the application for Safari, as for Firefox ([ADR-0014](../adr/0014-browser-addresses-and-private-windows.md)). A tester who uses Safari should compare the Accessibility trees of a private and a normal window ([#84](https://github.com/horarium/horarium/issues/84)).
- The `mode` property was not tried in Arc, Edge or Brave. A Chromium-family browser that does not answer it is recorded by application name only.
