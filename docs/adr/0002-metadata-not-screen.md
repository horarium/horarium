# ADR-0002: Collect metadata, never record the screen

- Status: Accepted
- Date: 2026-12-14

Touches these invariants ([architecture §2](../architecture.md#2-principles)):

- I1: activity data does not leave the computer.
- I8: text from windows is untrusted input.

## Context

A time tracker can learn what a person does in two ways: from metadata the system already exposes (application, window title, document path, page address, idle state), or from the pixels on the screen, by screenshots or video with text recognition or a vision model. [Architecture §1](../architecture.md#not-in-10) puts screen recording and screenshots outside version 1.0, and [§11](../architecture.md#11-security-and-privacy) calls the tracker's data the most sensitive on the machine.

[Architecture §16](../architecture.md#16-decision-registry) named what could change the decision: measurement shows the model handles text poorly. Stage 0 measured it:

- **P1** ([`docs/stage-0/p1-collection.md`](../stage-0/p1-collection.md)): titles come out for every application tried. WhatsApp, Claude and Calendar give only the application name, so their activity stays at the application level.
- **P2** ([`docs/stage-0/p2-model.md`](../stage-0/p2-model.md)): small models, given only window text and constrained to a JSON schema, assigned 79.1% (Gemma 4 E4B) and 78.0% (Qwen3.5-4B) of labeled time to the right project, with 93.0% precision for the time assigned at confidence 0.8. The ceiling on this dataset is 99.4%. The criterion is 80% for the model alone, which was just missed. The misses concentrate in two projects, mostly chats in one messenger whose window title is a person's name and says nothing about the project. The figure is for the model alone, without rules, similarity or examples, and the product figure comes from measuring the cascade ([#113](https://github.com/horarium/horarium/issues/113)).

P2 does not show that text is the limit: the model alone is 0.9 points short, and the cascade and few-shot examples are not measured yet. It also shows no evidence that pixels would repair the misses in a way a person would accept.

## Decision

Horarium collects metadata only: the signals in [architecture §5](../architecture.md#5-collection-on-macos). It never records the screen, never takes screenshots, and never sends pixels to a model. The one permission it requires is Accessibility. The optional system window list that needs Screen Recording permission in §5 reads titles of applications without Accessibility support. It is off by default and does not record the screen.

The model works on text: window titles, document paths, addresses and entity keys that the catalog extracts. Because that text is untrusted (I8), the model's answer is constrained by a schema and never acts on its own.

## Consequences

- The privacy story is simple and checkable: the database holds no images, so a leak of it cannot expose what was on screen.
- One required permission, Accessibility.
- Some activity cannot be told apart by text: chats whose title is only a person's name, and applications that give only their name. They stay at the application level, or are assigned by a person or by a rule on the entity.
- The privacy filter ([ADR-0012](0012-privacy-filter.md)) works on text before anything is stored.
- This ADR does not claim that text reaches 80%. That depends on the cascade measurement.

## What would reopen it

The cascade of rules and model, measured with few-shot examples on the maintainer's private set and confirmed on the held-out set, stays below the criterion because of activity that only the screen can identify. Then a new ADR weighs an optional, off-by-default, on-device screen text step, and this one becomes `Superseded`.

## Alternatives considered

- **Periodic screenshots with a vision model (the approach of some other trackers):** richer, but stores the most sensitive data there is, needs the Screen Recording permission, costs far more memory and energy, and is a much larger threat to I1.
- **Screenshots with text recognition kept only as text:** removes the images, but still reads everything on screen, including what the window title hides on purpose, and still needs Screen Recording.
- **Metadata plus an optional screen step, on by default:** makes the first-run permission story worse for a gain nobody has measured.
