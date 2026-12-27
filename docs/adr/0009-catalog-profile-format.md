# ADR-0009: Catalog profile format

- Status: Proposed
- Date: 2026-12-08

## Context

App and site knowledge is data (invariant I5, [architecture §6](../architecture.md#6-app-and-site-catalog)). Profiles are a public format that third parties write, and they are applied to untrusted text (I8). The architecture shows two examples but does not say how inheritance, URL stripping or example checks behave. ADR-0005 covers the decision to keep the catalog as data; this record fixes the format ([issue #5](https://github.com/horarium/horarium/issues/5)).

## Decision

A profile is one YAML document in `catalog/apps/` or `catalog/sites/`. [`catalog/schema.json`](../../catalog/schema.json) describes the fields. Unknown fields, anchors, aliases, tags and unquoted non-string values are rejected.

- **Families (apps only).** The base of family `f` is the profile with `id: f`, which declares `family: f`. A member declares `family: f` and takes `category`, `title.strip`, `title.patterns` and `entity` from the base unless it declares them itself. A declared list replaces the inherited one. `bundle_ids` and `examples` are never inherited. Families are one level deep.
- **Patterns** use the Rust `regex` crate, with a size limit per compiled pattern and at most 32 items in each list of patterns or query parameters. Each `strip` pattern removes its first match only, because iterating all matches is not linear in the worst case. The first of `patterns` that matches wins, so a pattern without named groups can exclude pages from later ones. A title, or the matched part of a URL, over 8 KiB yields no fields.
- **URLs.** Only `http` and `https` addresses are accepted. Credentials, the fragment and the query are removed; a site keeps the parameters named in `url.keep_query`, reordered to match that list. Patterns see the path, followed by `?` and the kept parameters, percent-encoded as in the address. Hosts match exactly, except for the wildcard form in the amendment of 2026-12-18.
- **Examples** are mandatory. One passes when the extracted fields equal `expect` exactly, so an unexpected extra field is a failure. A site example must be on one of the profile's hosts. Examples do not check the `entity` id: loading only checks that every placeholder of `entity.from` is a group of some pattern, so a template that joins the right fields in the wrong order still passes. Review checks the template.
- A bundle identifier, app id or host belongs to one profile (a bundle id may be shared by profiles with distinct `app_names`: [ADR-0020](0020-app-names.md)).

The localized title markers of architecture §6 are not part of this version: no profile needs them yet, and the field will be added with the first one that does.

## Consequences

A profile cannot run code or make matching slow without bound. Adding a field to the format is a change to the loader and the schema together; a test checks that both reject the same common mistakes. Older versions reject newer profiles that use new fields. The schema cannot express every rule (family resolution, pattern syntax, that placeholders name a capture group), so an editor may accept a profile that the loader rejects. Known gaps: a family base must declare `family` equal to its own `id`, and then needs its own `category` (the schema cannot compare the two fields); a `hosts` entry is limited to the source grammar of an entity key (amendment of 2026-12-27), but the schema does not check the numeric forms of IPv4 that the URL parser rewrites, or invalid punycode (`xn--`) labels.

## Amendments

- 2026-12-15. `entity.fallback` is the id used when a pattern matched but `from` could not be filled. See [ADR-0018](0018-entity-fallback.md).
- 2026-12-17. An app profile may name an extraction method with `method`, and an example may give `method_value`, the text the method read. The method's field is usable in `entity.from`. A family member does not inherit `method`. See [ADR-0019](0019-ax-field-method.md).
- 2026-12-17. `app_names` makes a profile apply only to applications of that name, and a bundle id may be shared by profiles with distinct names. See [ADR-0020](0020-app-names.md).
- 2026-12-18. A site host may be written `*.suffix`, for sites with one host per customer (Jira Cloud: `<organization>.atlassian.net`).
  - The wildcard matches **exactly one label** (at most 63 bytes, the DNS limit, because it ends up in an entity id) before the suffix: `acme.atlassian.net` matches `*.atlassian.net`; the bare `atlassian.net` and `a.b.atlassian.net` do not. A trailing dot is ignored, as for exact hosts.
  - `*` is allowed only as the whole first label, and the suffix must be a lowercase domain of at least two labels whose last label is not all digits, so `*.com`, `*`, `a*.example.com` and `*.1.2.3.4` are rejected. A URL parser reads a host that ends in a numeric label as an IPv4 address (or rejects it), so no address can match such a suffix; this also covers every IPv4 address.
  - The matched label is added to the extracted fields as `subdomain`, only when a pattern matched, and an entity template may use `{subdomain}`; this is how an entity keeps the organization. A pattern of a wildcard profile may not name a group `subdomain`. A profile with both wildcard and exact hosts has no `subdomain` on the exact ones, so a template that needs it yields no entity there (or its `fallback`).
  - Two profiles may not claim overlapping hosts, nor may one profile: the same wildcard twice, or a wildcard and an exact host it matches (`*.example.com` and `acme.example.com`). `example.com` and `*.example.com` do not overlap.
  - The loader and the schema reject the same malformed hosts, with one exception: the schema cannot say that the last label of the suffix is not all digits or that hosts do not overlap.
  - An older version has no wildcard: it reads `*.example.com` as a literal host name that no address has, so such a profile loads there but never matches, and is rejected only if its entity uses `{subdomain}`.
  - Why not a regular expression for hosts: patterns would then be matched against untrusted host names in a second place, and "two profiles claim one host" could no longer be checked at load time. One label keeps the match decidable, and the overlap rule keeps "a host belongs to one profile".
- 2026-12-27. A site host is limited to the source grammar of an entity key ([ADR-0022](0022-entity-key.md)): lowercase ASCII letters, digits, `.`, `_` and `-`, the host (not each label) not starting with `-` or `_`, at most 253 bytes, in non-empty labels; the same holds for the suffix of a `*.suffix` host. This removes the bracketed IP literal and the punctuation the host pattern allowed (``! " $ & ' ( ) + , ; = ` { } ~``), which give no entity key as the first entry; every entry is held to one grammar. An entity `kind` is at most 32 bytes. The loader and the schema agree on these grammar and length rules; the checks that only the loader makes (numeric forms of IPv4, invalid punycode labels, hosts claimed twice) are as before. No shipped profile is affected; an older profile with such a host no longer loads.

## Alternatives considered

- **Appending to inherited lists.** A fork could then not remove a pattern of its base.
- **Ignoring unknown fields.** A misspelled field would silently do nothing.
- **A wildcard that matches several labels.** `*.atlassian.net` would then also claim `a.b.atlassian.net`, which Atlassian does not issue, and two wildcards could overlap in more ways.
- **Generating the schema from Rust types.** The loader walks the YAML itself to report the line and field of an error, so there are no types to generate from.
