# ADR-0005: App catalog as data with mandatory examples

- Status: Proposed
- Date: 2026-12-08

Protects invariant **I5** ([architecture §2](../architecture.md#2-principles)): knowledge about applications is data, not code.

## Context

A window title is free text. Rules and the model work on entities (repository, file, channel, task), so recognition quality depends on extracting them ([architecture §6](../architecture.md#6-app-and-site-catalog)). The target for 1.0 is 150 applications and 200 sites. Applications change their titles, and people with different professions use different applications, so profiles must be cheap to add, fix and review, also for contributors who do not write Rust. Profiles from third parties process untrusted input (I8).

## Decision

Support for an application or a site is a YAML profile in `catalog/apps/` or `catalog/sites/`: identifiers or hosts, patterns, and the entity to build. A site profile also defines which query string parts are exceptions to their removal at collection time. A profile contains no executable code. Patterns use the Rust `regex` crate, whose matching time is linear in the length of the input for a given pattern. It has no backreferences and no lookaround: the loader rejects a pattern that the crate cannot compile, so such a profile fails CI. The limits on pattern size, list length and input length are in [ADR-0009](0009-catalog-profile-format.md). Families (Chromium browsers, JetBrains IDEs, VS Code editors) are described once, and members add only their differences.

Every profile carries `examples`, which run as tests. A profile without examples fails CI.

Where reading more than the title and URL pattern needs a method (a terminal's current folder, fields from the Accessibility tree), the method is implemented in code and the profile only names it. Naming an expensive method does not turn it on. Reading the Accessibility tree in Electron apps can slow them down, so the person enables it for each such application.

## Consequences

- Adding an application is a small reviewable change with its own tests: one profile per pull request.
- A third-party profile can extract wrong fields, but cannot run code or hang the app.
- A query string exception in a site profile widens what is written to the database, so review must treat it as a privacy change. An exception that is too broad could store secrets in raw records.
- A draft written by the local model can be checked by running its examples.
- The profile format becomes a public format. Changing it needs an ADR and care for existing profiles.
- We have to build and maintain a schema, a loader and an example runner. The `catalog` crate does no I/O.
- The format limits what a profile can express. New extraction methods still need code.
- Examples prove that a profile matches its examples, not that the application still produces such titles. Coverage measurement is needed to notice stale profiles.
- Examples must be synthetic: no real user activity data.
- The catalog is an input to a rebuild, together with raw spans, rules and primary decisions ([architecture §7](../architecture.md#7-data-model), [ADR-0003](0003-immutable-raw-spans.md)). A profile update can change activities and their entity keys for past time. It does not change assignments in a closed period or a compacted range.
- Open point: a stored primary decision keeps the entity key it was made with. How it follows a profile update that extracts a different key from the same spans is not settled ([architecture §17](../architecture.md#still-open) ties it to this ADR). This ADR does not decide it yet; it must be settled before the ADR is accepted.

## What would make us supersede this

No Stage 0 result is expected to change it. We would write a new ADR if declarative patterns could not reach the goal of at least 90% of time recognized at level L1 or higher for first users, or if profiles for common applications repeatedly needed their own code.

## Alternatives considered

- **Extractors written in Rust, one per application.** Full expressive power and type checking. Rejected: every profile needs Rust knowledge, and contributions become much harder to review.
- **Scripted plugins (for example Lua or JavaScript).** Flexible without recompiling. Rejected: third-party code would run next to the most sensitive data on the machine, could hang the app, and would need a sandbox to maintain.
- **Let the local model extract entities from titles.** No profiles to write. Rejected: the tracker and rules must work without the model (I4), and extraction must give the same result on every rebuild (I2).
- **Data profiles with optional examples.** Lower barrier for contributors. Rejected: nothing would show what a pattern is meant to match, or catch a change that breaks it.
