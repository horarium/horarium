# collector-macos

The only crate with macOS system calls ([architecture §12](../../docs/architecture.md#12-repository-structure)). It holds `MacCollector` and the probe for Stage 0 check P1 ([roadmap](../../docs/roadmap.md#stage-0-feasibility-checks)), whose results are in [`docs/stage-0/p1-collection.md`](../../docs/stage-0/p1-collection.md).

On other systems the crate builds, its tests run, and the programs only say that they need macOS.

## The collector

`MacCollector` implements the `Collector` interface ([architecture §5](../../docs/architecture.md#collector-interface)). It samples once per second, on every application switch and on every change of the session, and sends an input when something changed, when a person comes back after a pause, and otherwise every third second. Its own process is not recorded: while that process is in front the sample is a gap, as when nothing is in front, and its windows are not read.

| Field | What it holds |
|---|---|
| `app` | Bundle identifier and name. The identifier is empty for a process that has none |
| `window_title` | `AXFocusedWindow` → `AXTitle`, without Unicode direction marks |
| `document` | `AXDocument` when it names a file. A page address there is dropped |
| `url` | The address of the active tab, as read; the privacy filter strips it. By default only Chromium-family browsers with Automation allowed: `AXDocument` when it is a web address, Apple Events otherwise. When recording of unknown windows is on, also Safari (`AXDocument`, or Apple Events matched to the focused window by its title), Firefox and a declined Chromium browser (`AXDocument`, where it carries the address) |
| `method_field` | The text an extraction method read from the window's Accessibility tree ([ADR-0019](../../docs/adr/0019-ax-field-method.md)). Off unless the person lists the application under `ax_field` in `settings.json`; missing when the method is off, the search finds nothing (a text already found for the same window and title stays through one such search), or the window is not read |
| `private` | An incognito window of a Chromium-family browser, or a declined one whose title says so. Other browsers do not tell: see below |
| `signals` | Not collected yet |
| `state` | `Asleep` from the sleep notification until the wake one, an unlock or a switch back; `Locked` while the screen is locked or another user's session is in front; otherwise `Active`. While locked or asleep the screen is not read: `app` is empty and the other fields are missing |

Accessibility is asked on its own thread. A sample waits for it at most 1.2 s; what has not arrived by then is missing. A request that fails with `-25204` right after a switch is tried once more.

An Apple Event waits at most 0.25 s. Until a Chromium window has told whether it is incognito, only the application is recorded, so titles are missing while the Automation dialog is open. Where the private state cannot be known (Safari, Firefox, Zen, and Chromium with Automation declined), only the application is recorded, except a Chromium window with an incognito marker in its title while Automation is declined, which is private and records nothing. `MacCollector::new(UnknownPrivate::Record)` records them all, private windows included; `MacCollector::new(UnknownPrivatePolicy::record_for(["com.apple.Safari"]))` records only the browsers named. A Chromium window whose title carries `(Incognito)`, `(InPrivate)` or `(Private)` while Automation is declined is dropped under any policy ([ADR-0014](../../docs/adr/0014-browser-addresses-and-private-windows.md), [ADR-0021](../../docs/adr/0021-browser-opt-in.md)).

Sleep, wake and user switches come from `NSWorkspace`. The screen lock comes from the distributed notifications `com.apple.screenIsLocked` and `com.apple.screenIsUnlocked`, which Apple does not document. A collector that starts while the screen is already locked learns of it only at the next notification.

The program that subscribes must run the main run loop, or application switches and the notifications are not seen. The notification of a coming sleep holds the main thread until the sink has the asleep input, at most 3 s, so the sink must not wait for the main thread.

To see what it reports, and the spans made of it, for ten minutes (or the number of seconds given):

```bash
cargo run --release --locked --package horarium-collector-macos --example inputs -- 600
```

With `record-unknown` after the number, it records the windows that may be private. With `permissions` in place of the number, it prints the permission report, without a prompt, and ends.

The privacy warning below applies: the output is your real activity. Of a window known to be private only that fact is printed. A browser the collector does not know, and with `record-unknown` also Safari, Firefox and a declined Chromium browser, has its private windows printed like any other, except a declined Chromium window whose title carries `(Incognito)`, `(InPrivate)` or `(Private)`: that one is private.

To print the Accessibility tree of one window, for a diagnosis on a Mac:

```bash
cargo run --locked --package horarium-collector-macos --example ax_tree -- --delay 3
```

The target is the frontmost window of the frontmost application, or of `--bundle-id <id>`. `--delay <seconds>` waits before reading. `--manual-accessibility` sets `AXManualAccessibility` on the application first. `--max-depth` (default 40) and `--max-nodes` (default 5000) bound the walk.

Each element is one line, indented by depth:

```text
<depth> <AXRole>[/<AXSubrole>] frame=<x>,<y> <w>x<h> title=<text> value=<text> desc=<text> children=<n>
```

By default every title, value and description is printed as `#<6 hex> len=<n>`: HMAC-SHA-256 of the text with a key drawn for that run, so the same text gives the same hash within the run and the text itself is not printed. Empty strings print as `""`. `--show <text>` (repeatable) prints a text verbatim when it equals `<text>` exactly. `--raw` prints every text verbatim and warns on standard error that the output must not be shared. A read the application did not answer prints like an absent attribute; `failed_reads=` after the tree counts them, the search for the window included, so repeat the run when it is not 0. Verbatim text has control characters replaced by spaces and invisible format characters removed, as in the probe. The example writes to standard output only. It sends no Apple events and no clicks or keys.

## What the probe prints

Once per second, one JSON line about the application in front. A sample that takes longer than a second is followed by the next one at once: a slow browser can hold one sample for up to about two seconds (Apple Events time out after one second, each Accessibility request after a quarter of a second, the Firefox search after half a second), so lines can be more or less than a second apart.

| Field | Source |
|---|---|
| `bundle_id`, `app_name` | `NSWorkspace` |
| `window_title` | Accessibility: `AXFocusedWindow` → `AXTitle` |
| `document_path` | Accessibility: `AXDocument` |
| `url` | Apple Events (Safari, Chrome, Edge, Brave, Vivaldi, Opera, Arc); the Accessibility tree (Firefox, Zen) |
| `idle_seconds` | Time since the last input |
| `errors` | Why a field could not be read |

A field that is not available is `null`. The query string, fragment and credentials of an address in `url` or `document_path` are removed.

`window_title` is not redacted: only control and format characters are stripped. It may contain full URLs, query strings included.

## Privacy

The output is your real activity. The probe has no exclusion list and **does not drop private browsing windows**. It writes to standard output only and sends nothing anywhere. Close private windows and anything sensitive before a run, delete saved output afterwards, and never commit it or paste it into an issue.

## Permissions

Both are granted to the application that starts the probe, which is your terminal (Terminal, iTerm2, Ghostty), not the probe itself.

| Permission | Needed for | How to grant it |
|---|---|---|
| Accessibility | Window titles, document paths, Firefox addresses, and `method_field` for an application listed under `ax_field` | The first run shows a dialog. Or: System Settings > Privacy & Security > Accessibility, switch the terminal on. It takes effect on the next sample, without a restart |
| Automation | Addresses from Safari and Chromium-family browsers | macOS asks once for each browser, the first time the probe reads it while it is in front; choose Allow. To change it later: System Settings > Privacy & Security > Automation |

Without Automation permission a line carries `Apple Events: error -1743` in `errors`. While the dialog is open, `-1712` (timeout) is expected.

## Run it

Prerequisites: the Xcode command line tools (`xcode-select --install`) and Rust installed through `rustup`, which picks up the version pinned in `rust-toolchain.toml`. Check that `which cargo` prints `~/.cargo/bin/cargo`; a Homebrew `rust` earlier in `PATH` is too old. Close private browser windows first: the probe does not skip them yet.

From the repository root:

```bash
cargo build --release --locked --package horarium-collector-macos
target/release/horarium-macos-probe
```

Stop it with Ctrl-C. `--duration SECONDS` stops it by itself.

For the CPU figure, run it for ten minutes under `time` while you work as usual, and keep the output out of the terminal so that drawing it does not disturb the measurement:

```bash
umask 077 && mkdir -p ~/horarium-p1
/usr/bin/time -l target/release/horarium-macos-probe --duration 600 > ~/horarium-p1/p1.jsonl
```

Load is `(user + sys) / real`, from the first line that `time` prints. The [target](../../docs/architecture.md#target-figures) is under 1% of one core, that is, under 6 seconds of CPU in 600. Then delete `~/horarium-p1/`.

The figure covers the probe only. The browsers and system services also spend time answering it; note anything unusual you see in Activity Monitor.
