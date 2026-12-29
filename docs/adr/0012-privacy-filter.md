# ADR-0012: Privacy filter, private windows and the exclusion list

- Status: Proposed
- Date: 2026-12-10

## Context

[Architecture §5](../architecture.md#privacy-during-collection) says what is never recorded. Implementing it ([issue #25](https://github.com/horarium/horarium/issues/25)) showed that the snapshot of [ADR-0010](0010-snapshot-stream-and-replay.md) cannot say that a window is private, that its `url` was specified as already stripped (so a site could not keep an allow-listed parameter), and that addresses also appear in titles and in the document ([check P1](../stage-0/p1-collection.md#result)).

## Decision

**One filter in the core.** `PrivacyFilter` in `crates/collector-api` runs on every input before the coalescer. A withheld snapshot becomes a `Gap` with the same time and input age.

**The collector reports the address as read.** `Snapshot.url` may carry a query, a fragment and credentials; the filter removes them. Nothing may store or log an input that has not passed the filter.

**Private windows are a flag**, `Snapshot.private`, set by the collector. It is not in `Signals`, which describe presence and are stored with a span. The replay format becomes version 2; version 1 is dropped and its fixtures are migrated, as nothing else reads it.

**The exclusion list is data**: YAML with `bundle_ids` and `hosts` ([`catalog/exclusions.yaml`](../../catalog/exclusions.yaml), built into the program). A user's list adds to it and cannot remove from it. It is the file `exclusions.yaml` next to the database, in the same format, read by `horarium_commands::load_exclusions`, which the app calls when it starts, before it opens its recorder: a missing file is no user list; a file that is a link, that group or others can access, that is over 256 KiB or that does not parse is an error, and the app must not record. Editing it comes with the settings. A host covers its subdomains. A bundle identifier is written in full: one that holds `*` is an error, because identifiers are compared literally and it would exclude no application. A list that cannot be read is an error, never an empty list.

**Addresses.** Excluded hosts are looked for in `url`, in a `document` that is an address, and in addresses shown in the title, including those wrapped in `view-source:`, `blob:` or `filesystem:` (an address wrapped more than eight times is withheld). `http` and `https` go through the catalog's sanitizer; `file` loses query and fragment; any other scheme is reduced to the scheme.

**Titles.** Only words that hold an address change: `scheme://`, or a host followed by a path or a parameter. The address loses credentials, query and fragment, with no allow-list, as site patterns read `url` only. A host followed only by `?` or `#` (`bank.example?session`) is checked against the exclusion list but keeps its text, because `main.rs#L10` has the same form. A word that is a file path (`/…`, `~/…`, `./…`) is not read for scheme-less addresses. A `document` is an address only when its scheme is followed by `//`, or is one of the closed list in `document_address` (the wrappers `view-source:`, `blob:` and `filesystem:`, whose host is checked, and the opaque schemes `data:`, `javascript:`, `about:`, `mailto:`, `tel:`, `sms:`, `facetime:`, `callto:`, `magnet:`, `news:`, `urn:`, `geo:`, `sip:`, `xmpp:`, `bitcoin:` and a few more), or when what follows the colon holds `?`, `#` or `@` (so `slack:open?token=…` is reduced to its scheme, at the price of a relative path like `notes:plan?.md` losing its name); a drive path (`C:\…`) or a relative path with a colon (`report:final.pdf`) is a path, not an address, and is kept as it is. A `name:rest` document whose scheme is not on the closed list, is not followed by `//`, and whose rest has no `?`, `#` or `@` (`spotify:track:abc`) is kept as it is too; adding the scheme to the closed list is how such a form gets reduced. A host written straight after a colon (`see:bank.example`) is checked the same way and keeps its text. A `data:` or `javascript:` address ends the title; the dropped rest is still read for excluded hosts. A host named in prose neither changes nor excludes anything.

**Locked and asleep** snapshots pass without application, title, document and URL, whatever was in front, because the coalescer stores nothing about the screen then; an excluded application in front does not turn locked time into a gap.

## Consequences

- A site is not recognized when the collector reads no address and the title shows none (check P1: Firefox gave an address in 78% of samples). Excluding the application is the only certain way.
- The title rule is a heuristic. An address written in an unusual way can keep its query, and a secret in a path or in prose stays ([§11](../architecture.md#11-security-and-privacy)).
- A collector that cannot tell that a window is private leaves the flag unset. Detecting private windows is left to the collector and the browser profiles.
- The bundle identifiers of the default list are to be checked on a Mac.

## Alternatives considered

- **Strip in each collector.** Rejected: privacy rules would live in platform code, untested on Linux (I6).
- **A reader for replay versions 1 and 2.** Rejected: only the fixtures use version 1.
- **Remove every `?…` from titles.** Rejected: it damages ordinary titles.
