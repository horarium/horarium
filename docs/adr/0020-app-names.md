# ADR-0020: Application names next to bundle ids in app profiles

- Status: Proposed; accepted when merged
- Date: 2026-12-17

## Context

An app profile is found by bundle id ([ADR-0009](0009-catalog-profile-format.md)). Apps built with ToDesktop share bundle ids: Cursor and Grok Build both report `com.todesktop.230313mzl4w4u92` ([Stage 0 P1](../stage-0/p1-collection.md), rows 15 and 16). A profile for one of them would claim the other (issue #79). The collector also reports the application's name (`AppRef.name`), but the format has no way to use it.

## Decision

An app profile may declare `app_names`: a non-empty list of unique strings, none empty or with a leading or trailing space, tab or line break.

- **Matching.** A profile with `app_names` applies when the bundle id is in `bundle_ids` and the application's name is in `app_names`. The comparison is exact and case-sensitive, with no trimming: the same as for bundle ids and hosts, and no Unicode rule enters a public format. The list covers a renamed or localized app. The name comes from the application and is untrusted (I8); it is only compared.
- **No inheritance.** Like `bundle_ids`, `app_names` is an identifier and a family member never takes it from its base.
- **Lookup.** `Catalog::app` takes the bundle id and the name. An unknown or empty name selects no profile that has `app_names`: an unclassified span is better than Grok Build recorded as Cursor. A profile without `app_names` applies for any name, as before.
- **Uniqueness.** A (bundle id, application name) pair belongs to at most one profile. Two profiles may share a bundle id only when both declare `app_names` and no name is in both. A profile without `app_names` cannot share a bundle id with another profile. So a lookup has at most one match and needs no precedence rule.
- **ToDesktop.** A bundle id starting with `com.todesktop.` is assigned by the builder, not by the product, so a profile that lists one must declare `app_names`. The loader and the schema both enforce it.
- **Negative examples.** An example with `app_name` and no `expect` says that another application with this name, on any of the profile's bundle ids, must not select the profile. It needs `app_names` in the profile and may not also have `expect`. It fails when the lookup selects the profile. Other examples are unchanged and do not depend on the name.

## Consequences

Cursor gets a profile in the VS Code family, with `app_names: [Cursor]`. A profile that uses `app_names` is rejected by an older Horarium. `Catalog::app` changes its signature, and its only callers so far were tests. The Stage 0 windows of Cursor had a short generic title without file or workspace, so its title format is assumed to be the VS Code default until it is checked on a Mac.

## Alternatives considered

- **A single `app_name` string.** A renamed or localized application would need a second profile, which the uniqueness rule would then have to allow.
- **Case-insensitive or trimmed comparison.** It adds a Unicode rule to the format, and the list already covers variants.
- **Guessing the only name-restricted profile when the name is unknown.** It would record Grok Build as Cursor.
- **An unrestricted profile next to restricted ones as a catch-all.** Once a bundle id is known to be shared, an unrestricted profile for it is the mistake this ADR prevents. A catch-all can be added when a profile needs one.
- **Not enforcing the rule for ToDesktop ids.** The next ToDesktop profile written without a name would claim every app built that way.
