# ADR-0021: The per-browser opt-in to record where private windows cannot be detected

- Status: Proposed
- Date: 2026-12-18

## Context

[ADR-0014](0014-browser-addresses-and-private-windows.md) withholds the title, document and address of a browser window whose private state cannot be known (Safari, the Firefox family, and a Chromium browser with Automation declined), and leaves a way to record them: `MacCollector::new` takes `UnknownPrivate::Record`, which applies to every browser at once. Nothing sets it. [Issue #86](https://github.com/horarium/horarium/issues/86) asks for an explicit choice per browser, off by default, that says private windows of that browser will be recorded too. The choice is meant to be shown on the permissions screen ([#68](https://github.com/horarium/horarium/issues/68)); that screen ships without the toggle, which is [#192](https://github.com/horarium/horarium/issues/192).

The choice must survive a restart, be readable by the recorder before it starts, and be settable without the database open, as the exclusion list is ([ADR-0012](0012-privacy-filter.md)). It is a privacy setting, so an unreadable value must never mean yes.

## Decision

**Scope.** The opt-in names browsers by bundle identifier. It applies wherever ADR-0014's policy table says `Record`: Safari and Safari Technology Preview, the Firefox family, and a Chromium browser when Automation is declined for it, except a window whose title carries an incognito marker, which stays private whatever the opt-in says ([#85](https://github.com/horarium/horarium/issues/85)). A Chromium browser that answers `normal` or `incognito` is not affected. A browser Horarium does not know is recorded like any application whatever the file says.

**Collector.** `UnknownPrivatePolicy` gives an `UnknownPrivate` for each bundle identifier: a default (`Withhold`) and a set of browsers that are `Record`. `MacCollector::new` takes anything that converts into it, so `UnknownPrivate` for every browser still works. The policy lives behind a `PolicyHandle` that `MacCollector::policy_handle` gives out: a change applies from the next sample, in both directions. The Automation permission report lists Safari for each Safari identifier that is opted in, as ADR-0014 asks for the whole policy.

**Storage.** A file `browsers.json` next to the database and the exclusion file, not a table: the recorder reads it before it opens the database, and a person can inspect or delete it.

```json
{ "version": 1, "record_unknown_private": ["com.apple.Safari"] }
```

- No file means nothing is opted in. Unknown fields, another `version`, an empty identifier or one over 155 characters or with anything but ASCII letters, digits, `-`, `.` and `_`, more than 64 browsers, a file over 16 KiB, and a file that is not UTF-8 are errors.
- It is read and replaced under the same rules as the exclusion file: a regular file, not a link, mode 600 or stricter. A write goes to a temporary file and is renamed over the old one with mode 600.
- A file that cannot be used is an error, and the caller records as if nothing were opted in. It never repairs the file by itself.

**Command layer.** `horarium-commands` has `browser_opt_in_path`, `load_browser_opt_in` and `save_browser_opt_in`, and `BrowserOptIn` with `set(bundle_id, record)`. It does not know which identifiers are browsers: that list is the collector's, and an identifier it does not know has no effect. The desktop app loads the file when it starts and passes it to the collector, and exposes `browser_opt_in` and `set_browser_opt_in` commands to its window.

**Turning off is immediate, turning on is saved first.** The app keeps the opt-in its collector uses, and `set_browser_opt_in` changes that set and the running collector through the handle, then writes the set to the file. Changes run one at a time. The file is read once, when the app starts: an edit of it while the app runs is not applied by a later change, so an opt-out cannot switch another browser on, and `browser_opt_in` reports what is recorded, not what the file says. Opting out applies to the running collector first and then saves, so that a failed save cannot leave a browser recorded that is shown as off. If that save fails, the app removes the file, since no file means nothing is opted in, so that a restart does not record the browser again, and the error tells the window whether that worked. Opting in saves first and then applies, so that a browser is never recorded without a saved choice. An opt-out replaces a file that cannot be read, since it can only record less; an opt-in checks the file first, and reports one that cannot be read and leaves it.

**Consent is part of the call.** Opting in needs `acknowledged: true`, which the switch of #192 passes only after it has shown the consequence: "Private windows of this browser will be recorded too", and that a site on the exclusion list can be missed where the page address is not available (Firefox without `AXDocument`, Safari with Automation declined), because the filter needs the address to exclude a site and the person's own exclusion list, loaded when the app starts, has the same limit. The wording is the screen's to own. The toggle is off until the person turns it on, per browser.

**Trust.** `browsers.json` is writable by any process of the same user, like the exclusion file, and unlike it widens what is recorded. A process that can write it can already read the database and the status file, but it could not read private-window titles that were never recorded. The opt-in is a decision of the person only: it is not an MCP tool and no agent surface writes it, though the command layer is shared (architecture §10). The active opt-in is also shown outside the settings: the app writes the browsers it records although their private state is unknown to the status file (`records_private`, format version 2), and `horarium status` and `horarium doctor` print them.

## Consequences

- Existing users have no file and so no change: every browser stays withheld.
- A person can opt Safari in and keep Firefox withheld, and opting out stops recording at once.
- The permissions screen has a read and write path and no storage of its own to build. The screen of #68 shows permission states only and does not read this list; the switch of #192 decides which browsers to offer from the `private_unknown` list of the collector's permission report: the installed browsers without a private-window signal (Safari, the Firefox family) and a Chromium browser whose Automation is declined, each with its reason and whether the running policy records it. A Chromium browser whose Automation is declined is listed; one that is closed and opted in stays listed, because the system reads Automation only while a browser runs. One with Automation granted is not listed, because an opt-in has no effect on it.
- An opt-in for a Chromium browser does nothing while Automation is granted and takes effect again if Automation is later declined. The switch of #192 shows it from `browser_opt_in`, which reports what is recorded, not from the permission report.
- A new public file format, `browsers.json`, to keep compatible: `version` is there for that.

## Alternatives considered

- **A table in the database.** Rejected: the recorder would need the database to know what to record, and `horarium` commands that only read it could not tell the choice without opening it.
- **A section in the exclusion file.** Rejected: that file only ever adds exclusions, so a typo can only record less. A switch that records more needs its own file, so the two cannot be mixed up.
- **One switch for all browsers.** Rejected by #86: opting Safari in must not record Firefox.
- **Apply a change on the next start.** Rejected after review: it is safe for opting in but not for opting out, where a browser shown as off would keep being recorded until the app quits.
- **A bundle identifier list validated against the collector's browsers in `commands`.** Rejected: `commands` is not platform code and must not depend on the collector. The collector ignores names it does not know.
