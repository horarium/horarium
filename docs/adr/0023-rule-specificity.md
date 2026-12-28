# ADR-0023: Rule specificity, no priority, and conflicts

- Status: Proposed; accepted when merged
- Date: 2026-12-28

## Context

Decision order, step 3 says that of several matching rules "the more specific one wins" and that "rules of equal specificity are a conflict, which is shown to the person" ([architecture §8](../architecture.md#decision-order)). The `rule` table also lists a `priority` column ([§7](../architecture.md#7-data-model)). Neither text defines "more specific" or says how priority relates to it. The answer is a stored-behavior contract: rules are derived over past time on every rebuild, so a change in the order re-decides history outside closed periods. Rules are written by people, by agents and, after approval, from model suggestions. Titles and URLs are untrusted ([I8](../architecture.md#2-principles)). Issue [#226](https://github.com/horarium/horarium/issues/226).

## Decision

**Specificity** is a rank read from the written condition alone, never from the activity. It is five counters compared left to right, so a higher earlier counter wins whatever the later ones say:

| # | Counter | Leaves that count 1 |
|---|---|---|
| 1 | entity | an exact `entity.key` equality (a pinned decision) |
| 2 | location | URL host (equals, suffix), site host, URL path, document path, whatever the operator |
| 3 | title | every title leaf, `equals` included, and every catalog field leaf |
| 4 | application | bundle identifier, application name, app family, app profile, entity kind |
| 5 | negation | every `not`, whatever is inside it |

- `all` adds its members counter by counter.
- `any` takes its lowest member rank (the smallest tuple). It is only as specific as its weakest branch. Scored by the branch that matched, a page title could pick the rank and flip the winner between two rules that both match.
- `not` is `[0, 0, 0, 0, 1]`; the inner condition is ignored. With the inner weight, `not(entity.key == K)` would rank as a pin while matching almost everything. With zero, `all[A, not B]` would tie with `A` although it is narrower.
- Every counter is at most the leaf limit (64), so it fits a `u8`.
- The classification is an exhaustive `match` over leaf kinds with no wildcard arm: a new leaf does not compile until it has a class. Moving a leaf to another class changes decisions over past time and needs an amendment of this ADR.

Consequences of the order: a pin beats every rule whose rank counts no entity leaf; a location beats any number of title leaves, since the title is the field a third party writes freely (`title contains "Acme"` does not take a page from `url_host == news.example`); a title rule that should win inside a site is written `all[host, title]`. A catalog field counts as title: an app profile cuts its fields out of the title (a browser's `page` is the whole tab title), a site profile out of the URL, and both land in one map under shared names, so the condition cannot say which it reads. A field rule that should win inside a site is written `all[site, field]`. Operator strength (`equals` over `starts_with`) and literal length are not part of the rank: they are comparable only within one field, and length would make the winner depend on how long a folder name is. Adding a leaf to an `all` raises its rank, and adding a branch to an `any` never does.

**No `priority`.** The column is removed from the `rule` row in §7; it was never implemented. Above specificity, an integer would be a z-index that an agent or an approved suggestion can set high to beat a pin. As a tie-breaker it is one global number: raising one rule would silently settle every later tie of that rule and hide the conflicts §8 says are shown. Every conflict can be resolved in the conditions: narrow the winner, add an exception (`not ...`) to the loser, or pin. Adding a person-only tie-breaker later is additive, with all existing rules equal; removing one later changes outcomes.

**Conflict.** Take the enabled rules that match and have the highest rank. If they name one project, that project wins. If they name more than one, the decision is a conflict that lists all of them; lower-ranked matches are not part of it.

- Equal rank with the same project is not a conflict: the person has nothing to decide. The explanation names the rule with the lowest id as the headline and lists the other rules of the tie. The id picks among identical outcomes only, never between projects.
- A conflict gives no rule assignment, and it also blocks step 4: an applied model assignment must not choose between two approved rules. The decision therefore stays distinct from "no match".

**Disabled rules** take no part, neither as winners nor as members of a conflict.

**Archived projects.** A rule on an archived project takes part, and `decide` knows nothing about archiving. §8 lists the inputs of the engine as the activity, the rule set, the catalog and the primary decisions. Filtering on archive would add the project tree as a hidden input, and would un-assign or hand to another rule the open past time of the project at the next rebuild. The caller reports that new time lands on an archived project; archiving may offer to disable its rules, with the normal preview, as the person's choice.

**Explanation.** A winner carries the rule's id, origin and approver, the other rules of the tie and the rank. A rule set has unique rule ids, and `decide` does not depend on the order of the rules.

## Consequences

- Rank measures the written form, not the set of activities matched: `all[X, X]`, `not(not(X))` and De Morgan rewrites change it. It is not normalized; the editor shows the rank effect instead.
- Nested prefixes (`~/work/` and `~/work/acme/`) tie and are a conflict. The person resolves it by adding `not document starts_with ~/work/acme/` to the broad rule; the editor can offer that in one action.
- An exception raises the rank of the rule that carries it over every rule it tied with, not only the one it excepts. With a third rule on `~/work/beta/`, excepting `acme` from the broad rule makes the broad rule win over `beta`, and that conflict is no longer shown. Each nested rule needs its own exception in the broad one. The preview of a changed rule has to show every decision that changes.
- An `any[entity.key == K, title contains x]` ranks as a title rule even when it matched through K. The fix is two rules.
- An agent cannot edit a rule a person approved, but it can save a higher-ranked rule over the same activities, even over a pin. That is a check for `rule_save` in `commands`, not for `decide`: follow-up.
- A second confirmation of one entity key for another project makes two equal pins, a conflict of the person's own making. The confirm command should replace the earlier `confirmation` rule: follow-up.
- `entity.kind` is a category written in profiles and shared across applications and sites; it counts as application, never as entity. A site host leaf against a URL host leaf, and an app family against a bundle id, tie even where one is narrower: a conflict, resolved like nested prefixes.
- A pin is as trustworthy as entity extraction: an app entity id is parsed from a title, so a forged title can produce another key within that app's source, never in another source ([ADR-0022](0022-entity-key.md)).

## Alternatives considered

- **Catalog fields as location, or classed by field name.** The first lets title text outrank a host; the second makes rank depend on the catalog version.
- **Sum of fixed leaf weights.** Three title leaves outrank a pin.
- **Leaf count.** The same flaw, and padding with weak leaves pays.
- **Lexicographic tuple of the strongest leaf class plus a count.** `all[host, title, title]` beats `all[host, path]`, so padding with weak leaves pays.
- **`any` scored by the matching branch.** It needs the activity, and window text could choose the rank (I8).
- **`not` scored by its inner condition, or as zero.** See above.
- **An integer `priority`, above or below specificity.** See above.
- **Equal rank with one project is a conflict.** It forces a person to merge rules that already agree and makes splitting a top-level `any` into several rules costly.
- **Break a real conflict by rule id or age.** §8 says a conflict is shown to the person.
- **Filter archived projects inside `decide`, or disable their rules when archiving.** See above.
