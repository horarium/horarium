# ADR-0003: Immutable raw spans, stored primary decisions, recomputable derived layers

- Status: Proposed
- Date: 2026-12-08

Protects invariant **I2** ([architecture §2](../architecture.md#2-principles)): raw records change only through an explicit privacy action of the user, and derived layers are recomputed from raw records and the primary decisions with the same result.

## Context

Horarium turns window snapshots into activities, project assignments, time entries and reports ([architecture §7](../architecture.md#7-data-model)). The interpretation changes all the time: catalog profiles improve, rules are added and corrected, and extraction code has bugs. What was on the screen at a given moment cannot be collected again. A tracker that stores only its interpretation cannot apply a better one to the past, and cannot show that a reported total is right. Some of what is layered on top cannot be recomputed either: a person's decision is not a function of the screen, and model output is not deterministic.

## Decision

Raw spans are the only primary record of observed activity. Rules, the catalog, the model, agents and rebuilds do not change a released span. Spans that are not yet released are still being written: they are flushed every 5 seconds, and on idle active time ends at the moment of the last input ([architecture §5](../architecture.md#algorithm), [ADR-0010](0010-snapshot-stream-and-replay.md)). Once released, stored spans are modified or deleted only by the two privacy actions in I2: deleting a time range, and the retention period the user configured. Privacy filters (private windows, exclusions, query string removal) run before anything is written, so they do not edit stored records.

A rebuild (`horarium rebuild`) has these inputs:

- raw spans;
- the rules and the catalog;
- the **primary decisions**: manual, imported and agent assignments, applied model assignments, rejections (a person's undo of a model assignment), and every assignment in a closed period or a compacted range.

Primary decisions are stored, not derived. They are keyed by a time interval and an entity key (or the application, if there is no entity), never by an activity id. Activities and rule assignments outside closed periods and compacted ranges are derived. The same inputs give the same result. Projects, rules, suggestions, time entries and period locks (which record closed periods and compacted ranges) are primary data too; a rebuild does not produce them.

Closing a period stores its assignments as they are. A rebuild leaves them untouched, and they change only after a person reopens the period, or when a privacy action deletes the range. Deleting a time range also deletes the decisions and entries inside it.

Retention compaction follows [architecture §7](../architecture.md#storage). Before it runs, the effective assignments of the expired range are stored as primary decisions, and the range is then protected like a closed period. Titles and URLs in raw spans are replaced by the entity keys already extracted from them; a span with no entity key keeps only its application. Durations and totals are kept. The same compaction applies to activity titles, `suggestion` rationales, `model_run` inputs and responses, and `agent_audit` parameters and results. Time entries are excluded: their title and note are the person's own text.

## Consequences

- A better profile or a fixed bug can be applied to past time, except where assignments are protected. Rule preview can run against real history.
- Activity tables are derived, so their schema is cheaper to change than that of `raw_span`.
- Derivation must be deterministic: no dependence on the current time zone, wall clock, iteration order or a fresh model answer. The day comes from the local time stored with the record.
- A rebuild takes applied model assignments from storage. It never asks the model again, and does not depend on the `model_run` log.
- A rebuild or a migration never drops primary decisions in order to recreate them: it must preserve them, and a rebuild must not delete a model assignment that a rule now overrides. This does not stop a command from changing a decision where [architecture §8](../architecture.md#decision-order) allows it: an agent that replaces an agent assignment may remove the superseded one, and `agent_audit` is then its history ([ADR-0007](0007-rules-decide-model-suggests.md)).
- Decisions cannot depend on identifiers that a rebuild regenerates.
- Compaction is irreversible: later profile improvements cannot recover anything from the replaced text.
- The database holds both layers and grows with raw history.
- A mistake made at collection time (a wrong title or URL) stays in the raw record until a privacy action removes it. It can be corrected only in derived data.
- Open point: how stored decisions follow a catalog update that changes the entity key extracted from the same spans ([architecture §17](../architecture.md#still-open), [ADR-0005](0005-catalog-as-data.md)).

## What would make us supersede this

A privacy requirement that the two actions in I2 cannot satisfy. No Stage 0 result is expected to change the decision. We would also write a new ADR if keeping raw spans made the database impractically large on real use.

## Alternatives considered

- **Store only activities, extracted at collection time.** Smaller, and less sensitive text is kept. Rejected: profile improvements and bug fixes could never reach the past, and totals could not be checked against what was observed.
- **Mutable spans, edited in place by corrections and cleanup.** One table and simple queries. Rejected: the original observation is lost after the first edit, and a rebuild would no longer give the same result.
- **Derive every assignment on each rebuild, storing none.** Less to keep and migrate. Rejected: a person's decision cannot be recomputed, model output is not deterministic, and an edited rule would change closed periods.
- **Event sourcing for every change, including decisions by people.** Gives full history and undo. Rejected for now: it adds an event format and replay logic for decisions that can be stored directly. Observed activity is protected by I2 without it. The price is that stored decisions have no full change history.
