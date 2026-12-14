# ADR-0001: Rust core, Tauri shell, web UI

- Status: Accepted
- Date: 2026-12-14

Touches these invariants ([architecture §2](../architecture.md#2-principles)):

- I6: the core knows nothing about the platform; macOS code lives only in the collector.

## Context

[Architecture §4](../architecture.md#4-stack) chooses Rust for the core and the macOS collector, Tauri 2 for the shell, and React with TypeScript and Vite for the UI. The UI choice is the most expensive part to reverse. The main argument for it is the way the project is developed: agents work on it daily and run on Linux, and a UI that opens in a browser on recorded data can be checked automatically, while a native one can only be checked on a Mac. The price is a less Mac-like look.

[Architecture §16](../architecture.md#16-decision-registry) named what could change the decision: Stage 0 shows that Accessibility bindings from Rust are unreliable, or the UI looks unacceptable. Stage 0 has reported on both:

- **P1, collection** ([`docs/stage-0/p1-collection.md`](../stage-0/p1-collection.md)): Rust bindings to Accessibility gave a window title for every application tried (15 applications tried: 10 with a full title, 5 with only the application name or a generic title), and the page address in Chrome and Firefox, both through the Accessibility tree. Apple Events returned `-1712` in Chrome while the Automation dialog was open, so they were not shown to work; they belong to the Safari, Arc and Chromium address work. The bindings followed every application switch. The load was 0.17% of one core over 8 minutes (target: under 1%), with 34 MB maximum resident memory. The report concludes that the Rust bindings are enough and no Swift helper is needed. Safari and Arc were not tried because the maintainer does not use them.
- **P3, shell** ([#23](https://github.com/horarium/horarium/issues/23), [PR #41](https://github.com/horarium/horarium/pull/41)): a Tauri 2 menu bar app without a Dock icon runs. On 2026-12-10 the maintainer decided that signing and notarization are not needed until signed builds for other people in Stage 7 ([comment](https://github.com/horarium/horarium/issues/30#issuecomment-7588961261)). The embedded `llama-server` part of P3 belongs to [ADR-0004](0004-model-in-llama-server.md).
- The web UI is built in `apps/desktop/ui` and checked in a browser on fixture data on Linux, which is the reason for choosing it.

## Decision

The core is written in Rust, including the macOS collector, which uses bindings to Accessibility and AppKit. The shell is Tauri 2. The UI is a web UI in React, TypeScript and Vite, and TypeScript types are generated from Rust. Platform code stays in `crates/collector-macos` and `apps/desktop`; everything else builds and tests on Linux.

## Consequences

- One language for collection, logic and storage, with strict typing for time arithmetic, and tests on Linux from recorded events.
- Agents can check the UI in CI in an ordinary browser on a fixture database.
- The look is less native than SwiftUI. We accept that.
- Collection reads through Rust bindings. They return `AXError -25204` on the first sample after an application switch about one time in three; the collector retries once instead of recording a gap.
- Safari and Arc are not checked yet. They are checked when a tester uses them.
- If the collector fails on a Mac application, only `collector-macos` is replaced by a Swift helper. The core, the UI and the other ADRs do not change.

## Alternatives considered

- **Swift core and SwiftUI:** more native, but ties the core to Apple, makes the time arithmetic and the rules untestable on Linux, and leaves the UI checkable only on a Mac.
- **Rust core with a Swift helper for collection:** the fallback. P1 showed it is not needed, and a second language and process would add cost for no gain.
- **Electron shell:** heavier on memory for a program that runs all day.
- **A native Rust UI toolkit:** nothing mature enough on macOS, and agents could not check it in a browser.
