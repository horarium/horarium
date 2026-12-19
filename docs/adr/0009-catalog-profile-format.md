# ADR-0009: Catalog profile format

- Status: Proposed
- Date: 2026-12-08

## Context

App and site knowledge is data (invariant I5, [architecture §6](../architecture.md#6-app-and-site-catalog)). Profiles are a public format that third parties write, and they are applied to untrusted text (I8). The architecture shows two examples but does not say how inheritance, URL stripping or example checks behave. ADR-0005 covers the decision to keep the catalog as data; this record fixes the format ([issue #5](https://github.com/horarium/horarium/issues/5)).

## Decision

A profile is one YAML document in `catalog/apps/` or `catalog/sites/`. [`catalog/schema.json`](../../catalog/schema.json) describes the fields. Unknown fields, anchors, aliases, tags and unquoted non-string values are rejected.

- **Families (apps only).** The base of family `f` is the profile with `id: f`, which declares `family: f`. A member declares `family: f` and takes `category`, `title.strip`, `title.patterns` and `entity` from the base unless it declares them itself. A declared list replaces the inherited one. `bundle_ids` and `examples` are never inherited. Families are one level deep.
- **Patterns** use the Rust `regex` crate, with a size limit per compiled pattern and at most 32 items in each list of patterns or query parameters. Each `strip` pattern removes its first match only, because iterating all matches is not linear in the worst case. The first of `patterns` that matches wins, so a pattern without named groups can exclude pages from later ones. A title, or the matched part of a URL, over 8 KiB yields no fields.
- **URLs.** Only `http` and `https` addresses are accepted. Credentials, the fragment and the query are removed; a site keeps the parameters named in `url.keep_query`, reordered to match that list. Patterns see the path, followed by `?` and the kept parameters, percent-encoded as in the address. Hosts match exactly.
- **Examples** are mandatory. One passes when the extracted fields equal `expect` exactly, so an unexpected extra field is a failure. A site example must be on one of the profile's hosts. Examples do not check the `entity` id: loading only checks that every placeholder of `entity.from` is a group of some pattern, so a template that joins the right fields in the wrong order still passes. Review checks the template.
- A bundle identifier, app id or host belongs to one profile (a bundle id may be shared by profiles with distinct `app_names`: [ADR-0020](0020-app-names.md)).

The localized title markers of architecture §6 are not part of this version: no profile needs them yet, and the field will be added with the first one that does.

## Consequences

A profile cannot run code or make matching slow without bound. Adding a field to the format is a change to the loader and the schema together; a test checks that both reject the same common mistakes. Older versions reject newer profiles that use new fields. The schema cannot express every rule (family resolution, pattern syntax, that placeholders name a capture group), so an editor may accept a profile that the loader rejects. Known gaps: a family base must declare `family` equal to its own `id`, and then needs its own `category` (the schema cannot compare the two fields); a `hosts` entry is limited to lowercase ASCII labels without the characters a URL host forbids, or a bracketed literal with a colon and no `:::`, but the schema does not check the full IPv6 grammar or the numeric forms of IPv4 that the URL parser rewrites.

## Amendments

- 2026-12-15. `entity.fallback` is the id used when a pattern matched but `from` could not be filled. See [ADR-0018](0018-entity-fallback.md).
- 2026-12-17. An app profile may name an extraction method with `method`, and an example may give `method_value`, the text the method read. The method's field is usable in `entity.from`. A family member does not inherit `method`. See [ADR-0019](0019-ax-field-method.md).
- 2026-12-17. `app_names` makes a profile apply only to applications of that name, and a bundle id may be shared by profiles with distinct names. See [ADR-0020](0020-app-names.md).

## Alternatives considered

- **Appending to inherited lists.** A fork could then not remove a pattern of its base.
- **Ignoring unknown fields.** A misspelled field would silently do nothing.
- **Generating the schema from Rust types.** The loader walks the YAML itself to report the line and field of an error, so there are no types to generate from.
