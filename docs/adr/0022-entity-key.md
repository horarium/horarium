# ADR-0022: The entity key and its stored string form

- Status: Proposed; accepted when merged
- Date: 2026-12-24

## Context

The entity key is the unit of project assignment and of a model decision ([architecture §6](../architecture.md#catalog-rules)). Primary decisions are keyed by an interval and an entity key, and retention compaction keeps the key in place of the title and URL ([§7](../architecture.md#7-data-model)). So the string form is a stored format: changing it later re-keys stored decisions, and after compaction the titles needed to recompute a key are gone. Today `horarium-catalog` returns `Entity { kind, id }` without a source (issue #221). `model` depends on nothing but `jiff`, and `rules`, `activities` and `store` all need the key.

## Decision

The key is the triple `source:kind:id`, as `EntityKey` in `horarium-model`. The decision is to be strict now: accepting more later costs nothing, while adding normalization later is a migration over stored keys.

- **Source of an app profile.** The profile's `family` when it declares one, otherwise its `id`. Cursor and VS Code share `vscode:workspace:<name>`.
- **Source of a site profile.** The first entry of its `hosts`, never the host that matched, so `www.figma.com` and `figma.com` give one key. The order of `hosts` therefore matters. If the first entry is a wildcard (`*.suffix`, [ADR-0009](0009-catalog-profile-format.md), amendment of 2026-12-18), the source is the suffix: `*.atlassian.net` gives `atlassian.net`. The label the wildcard matched is never part of the source; it reaches the key only through `{subdomain}` in the entity template, so Jira Cloud gives `atlassian.net:task:acme/SHP-123`. The source is therefore always text written in a profile, never text from an address. A wildcard profile whose template does not use `{subdomain}` gives one key for all its hosts; examples do not check this, review does. In a profile with exact and wildcard hosts the source is still that of the first entry, and a template that needs `{subdomain}` gives no key on the exact hosts (or the fallback id). `example.com` and `*.example.com` do not overlap, so two profiles may claim them and then share the source `example.com`: one namespace, as in an app family, kept apart by kind or id.
- **Normalization.** Source and kind are lowercased (ASCII) and must then match their grammar. The id is trimmed of surrounding whitespace (`str::trim`) and otherwise kept byte for byte: case, inner whitespace and Unicode form are not changed. Google Docs ids and file paths are case-sensitive, and which source is case-insensitive is catalog knowledge. Trimming is the one Unicode rule of the format: `str::trim` removes the characters with the Unicode property `White_Space`, the no-break space and the ideographic space included, so another implementation must trim the same set. It is taken because padding of this kind in a title is layout, not part of a name ([ADR-0020](0020-app-names.md) keeps even trimming out of name matching). Unicode normalization (NFC) would go much further: it would tie the stored format to tables of a Unicode version and add them to `model`. The cost: `Acme/Shop` and `acme/shop` are two keys, as are an NFC and an NFD spelling of one name.
- **Grammar.** Source: `[a-z0-9][a-z0-9._-]*`, at most 253 bytes. Kind: `[a-z0-9][a-z0-9_-]*` (the grammar of a profile `kind` in the schema), at most 32 bytes. Id: non-empty after trimming, at most 1024 bytes, no control character (`char::is_control`). Neither source nor kind can hold `:`, so a host outside the source grammar gives no key for now: a bracketed IPv6 literal, and the punctuation the schema's host pattern still allows (any of the characters ``! " $ & ' ( ) + , ; = ` { } ~``, and a leading `-` or `_`). No shipped host is one; a wildcard entry gives its suffix. The loader and the schema should both narrow the host rule and limit `kind` to 32 bytes to match, keeping the `*.suffix` form, with an amendment to [ADR-0009](0009-catalog-profile-format.md), which today allows a bracketed literal; that change is added to the scope of the follow-up below (#223). A port is not part of the identity (as in catalog matching).
- **String form.** `source:kind:id`. Parsing splits at the first two colons and takes the rest as the id, so an id may contain `:` and round-trips without escaping. `FromStr` runs the same constructor as `EntityKey::new`, so the constructor is idempotent on its own output.
- **Too long or empty.** Rejected, never truncated: truncating would silently merge distinct entities, while a span with no key keeps its application (§7).
- **Prefixes inside entity ids.** Profiles that repeat their source in `from` (`notion.so:`, `figma.com:`, `figma:`, `notion:`, `obsidian:`) lose the prefix when keys are computed from extractions. `excel:`, `word:`, `powerpoint:`, `pages:`, `numbers:` and `keynote:` stay: those profiles share a family source and the prefix keeps a Word and an Excel document of one name apart. This is done in [#223](https://github.com/horarium/horarium/issues/223), which computes keys in `activities`, together with putting the main host first in `figma.com` and `notion.so`. It is not done here: until a source is attached, `Entity { kind, id }` is all there is, and removing the prefixes would make Figma and Notion documents collide.

## Consequences

`EntityKey` has no `Ord`: the derived order would differ from the order of the stored text. `EntityKey` exists in `model` with no stored use yet, so there is no CHANGELOG entry and no migration. `activities` computes keys from catalog extractions with the source rules above. The `entity` strings of the evaluation datasets and of the Timing import are labels of their own and are not keys of this format. Case or Unicode folding for a source that needs it can be added later as a profile option, which changes the keys of that source only.

## Amendments

- 2026-12-27 ([#260](https://github.com/horarium/horarium/issues/260)). The hosts and kinds that the Grammar item says give no key "for now" are now rejected: the loader and the schema narrow the site host rule to the source grammar, keeping the `*.suffix` form, and limit `kind` to 32 bytes ([ADR-0009](0009-catalog-profile-format.md), amendment of the same date). Every site host and entity kind that loads therefore fits the key grammar. This was done in #260, not in #223.

## Alternatives considered

- **The profile `id` as the source of an app.** Every fork of an editor would get its own key for one workspace, each assigned separately.
- **The matched host as the source of a site.** One site under two hosts would split one entity, and under a wildcard the source would be text from an address.
- **The wildcard entry as written (`*.atlassian.net`).** `*` would enter a stored grammar and read as a pattern wherever keys are compared.
- **A `source` field in each site profile.** It removes the dependence on the order of `hosts`, but it changes the catalog format. It can be added later, with the rule above as the default, without changing a stored key.
- **Case folding the id.** It merges distinct case-sensitive ids.
- **NFC, or rejecting non-NFC input.** Both need the Unicode tables, and the stored format would depend on their version.
- **Escaping `:` in the id, or another separator.** It complicates the documented `github.com:repo:acme/shop` form and buys nothing.
- **Truncating an over-long id.** It merges distinct entities.
- **The `id` of the profile declaring the template as the source for every kind.** It drops all prefixes (`excel:document:Budget`), but it is implicit: a member that overrides `entity` for another reason silently leaves its family's namespace.
