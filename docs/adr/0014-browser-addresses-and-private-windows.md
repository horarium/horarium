# ADR-0014: Browser addresses and private windows

- Status: Proposed
- Date: 2026-12-10

## Context

[Architecture §5](../architecture.md#privacy-during-collection) drops private browsing windows, and [ADR-0012](0012-privacy-filter.md) leaves detecting them to the collector. On macOS the address of the active tab comes through Apple Events ([issue #63](https://github.com/horarium/horarium/issues/63)), which a person allows for each browser. A Chromium-family window tells whether it is incognito (`mode`). Safari's scripting dictionary has no such property. `AXDocument` of a Chromium window carries the address whether the window is private or not.

## Decision

**Chromium family.** The window's `mode` is asked before anything of the window is recorded.

| Answer | Recorded |
|---|---|
| `normal` | Title, document and address |
| any other mode | Nothing: the snapshot is private |
| Automation declined (-1743) | The policy below |
| no answer (a timeout, the permission dialog still open, no `mode` property) | Application only |

Events are addressed to the process of the focused window, not to the bundle identifier, so that a second instance of the browser cannot answer for it. The front window of Apple Events must be the one Accessibility has focused: the focus is checked again after the answer, and a web address in `AXDocument` must equal the address of the front tab. Otherwise only the application is recorded. The same holds for a window whose `AXDocument` could not be read: without the page, a title would pass the exclusion of its site.

The answer is remembered for one window at a time, as the mode of a window never changes. `normal` is remembered only when the window's page was compared with the front tab. Errors are not remembered.

**Unknown private state fails closed.** `MacCollector::new` takes `unknown_private: Withhold | Record`, and `Withhold` is the default.

| Browser | `Withhold` | `Record` |
|---|---|---|
| Safari | Application only; no Apple Event is sent | Title, document and address |
| Firefox family (Firefox, Zen) | Application only | Title, document and the address in `AXDocument`, if any |
| Chromium family, Automation declined (-1743) | Application only | Title, document and the address in `AXDocument`, if any |
| Chromium family, Automation declined, title carries an incognito marker and the window was not confirmed normal | Private: nothing recorded | Private: nothing recorded |
| A browser Horarium does not know | Recorded like any application | Recorded like any application |

Where `Record` sends a title, it sends the page address it can read, because the privacy filter needs it to exclude a site. Nothing of a window is sent before its address is settled, and a failed read of `AXDocument` leaves the application only. So does a title or `AXDocument` that changed while the address was looked up, in every browser: the two could belong to different pages. A Chromium window with Automation allowed whose address neither `AXDocument` nor Apple Events give is recorded at application level too.

**Safari under `Record`.** The address in `AXDocument` is that of the focused window and is used when there is one. Otherwise Apple Events are asked, which answer about the front window: the address is used only if that window's name equals the focused window's title and the focus has not moved. A window that cannot be matched, or a lookup that gets no answer, leaves the application only: the address of another window is not used, and a title without its address could pass the exclusion of its site. With Automation declined, the title is recorded without an address.

`Record` accepts that the private windows of these browsers are recorded too, with one exception: a Chromium window with Automation declined whose title carries `(Incognito)`, `(InPrivate)` or `(Private)` is private under any policy ([#85](https://github.com/horarium/horarium/issues/85); see Consequences). The per-browser opt-in is [ADR-0021](0021-browser-opt-in.md) ([#86](https://github.com/horarium/horarium/issues/86)); the switch for it, on the permissions screen, is [#192](https://github.com/horarium/horarium/issues/192). A person's own exclusion list is loaded by the app at start ([#87](https://github.com/horarium/horarium/issues/87), [#108](https://github.com/horarium/horarium/issues/108)). A Chromium window that told it is `normal` before Automation was declined keeps its title, and the address that `AXDocument` carries, while it is the remembered window: the mode of a window never changes.

This replaces the criterion of [issue #63](https://github.com/horarium/horarium/issues/63) that a declined Automation keeps the title.

**Events are built by hand** with `NSAppleEventDescriptor`: `NSAppleScript` may run on the main thread only, and the collector asks from its own thread so that a slow browser does not stall the program.

## Consequences

- By default Safari, Firefox and a Chromium browser with Automation declined count time at application level only: no titles, documents or addresses. A declined Chromium window with an incognito marker in its title counts as private instead, and no time is counted for it.
- A browser Horarium does not know is recorded with its titles, private windows included.
- Detection may later lift this for Safari, from the Accessibility tree ([#84](https://github.com/horarium/horarium/issues/84)).
- With Automation declined, a Chromium window whose title contains `(Incognito)`, `(InPrivate)` or `(Private)` counts as private, under either policy ([#85](https://github.com/horarium/horarium/issues/85)). These are the English suffixes that Chrome, Edge and Brave put in the Accessibility title of a private window, as read on a Mac ([PR #170](https://github.com/horarium/horarium/pull/170#issuecomment-7953116852)). The marker can only mark a window private: a title without it proves nothing, and while the browser answers, its `mode` decides. `(Private)` also occurs in some page titles; such a page is dropped while Automation is declined, which costs one window and never records a private one. A localized browser, or one that words it differently (Arc was not checked), stays undecided and fails safe.
- While the permission dialog is open, and for a browser without `mode`, window titles are missing.
- A window that stops answering before it has been classified leaves a span with the application only.

## Alternatives considered

- **Record the title while the answer is pending.** Rejected: a new incognito window is when the browser is likeliest to be slow.
- **Send a gap while the answer is pending.** Rejected: the application in front is known not to be a secret, and the time would be lost.
- **Keep the modes of all windows.** Rejected: an entry could outlive its window and take a new private window for a normal one.
- **Record windows whose private state is unknown.** Rejected as the default: §5 promises that private windows are dropped.
- **Detect Safari private windows from the Accessibility tree.** Not part of this decision: the known signs are localized and untested ([#84](https://github.com/horarium/horarium/issues/84)).
