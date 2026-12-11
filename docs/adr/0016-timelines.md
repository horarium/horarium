# ADR-0016: Timelines, and a limit on how far a clock set ahead pins later runs

- Status: Proposed
- Date: 2026-12-11

## Context

[ADR-0010](0010-snapshot-stream-and-replay.md) and [ADR-0013](0013-pause-and-run-start.md) start a run no earlier than the last position, so that a system clock set back cannot put a run on time that was already recorded, withheld or silent. They leave one thing open ([issue #56](https://github.com/horarium/horarium/issues/56)): nothing bounds the lead. A clock that was once far in the future leaves records there, and every later run, in the running process and, through `resume_after`, across restarts, stays behind the end of the latest one. Until now a person released the pin by deleting the time range of the future records.

A bound that simply starts the run at the system time would overlap the stored spans that lie ahead, and spans of one source must not overlap ([architecture §7](../architecture.md#7-data-model)).

In this ADR a **timeline** is a stretch of recorded time under one rule: its spans do not overlap, and a run starts no earlier than where the previous one of it ended. This is a narrower sense than the single time axis of one run that ADR-0010 and ADR-0013 call "the timeline"; those texts now say "the position" where they mean that.

## Decision

**A new timeline starts when a run would start too far ahead of the system clock.** `CoalescerConfig::max_lead` is 24 hours by default. Where a run starts (the first input, an input after a break, a gap outside a run), the position is computed as before. If it lies ahead of the system time by more than `max_lead` (strictly more), the run starts at the system time, in the next timeline, and the position of the old one is dropped. Within the limit nothing changes. Only the start of a run is checked: a clock set back in the middle of a run does not break it, as before, and so does not start a timeline.

**The timeline is a number on the span.** `RawSpan` and the `raw_span` table carry it (schema version 2: a column `timeline`, 0 for every row written before, the unique index `(source, timeline, start_ns)`, and an index on `timeline` so that a read finds the lowest and highest timeline without a scan). The model's `Span` and `Interval`, the replay format and the output of the commands do not carry it. A restart resumes from the newest timeline: the store passes the timeline and end of the span with the highest timeline, and in it the latest start, to `resume_after(timeline, end)`. The same limit applies to that end when the first run starts.

**Reads show one timeline at every instant: the higher one.** Rows are never changed by a read. Where two timelines cover the same instant, a span of the lower one is cut to the time that no higher one covers, and split where a higher one covers its middle; the pieces keep its content, state and zone. The higher number is the timeline that the clock has caught up with, because a new timeline starts only after a clock correction: its time is the one the system clock vouched for later. If the lower one won, bogus future records would hide real recording as soon as real time reached them, which is the manual deletion this ADR replaces. A read, of a range or of the released or unreleased spans, is resolved over the time the spans it returns reach, not over the whole table, so a span cut by a higher timeline outside the range is cut in the answer too. The unreleased tail as read is its span of the highest timeline with the latest start, the same order the resume point uses. The one function that resolves lives in `store`, so `Store` and `store::read` (used by the CLI) cannot differ.

**A deletion works on rows of every timeline,** so a hidden loser loses its titles too, and a piece split off a row stays in its timeline.

## Consequences

- A clock set far ahead no longer pins later runs for ever. A person does not have to delete anything to release it.
- Two invariants of [architecture §7](../architecture.md#7-data-model) now hold for the spans as read, not for the rows: spans of one source do not overlap, and the sum of activity time for a day equals the sum of active raw spans. Rows of different timelines can overlap on disk. A released row still never changes (I2); what a read shows of it can shrink.
- Time that a lower timeline recorded and a higher one covers is not counted, even if the lower one was right. The case is a clock that was correct, was set ahead and recorded, and was corrected: the records made while it was set ahead are then covered by the later correct ones, which is the intent.
- After the clock was set back by more than `max_lead` in the middle of a run, the run keeps its place on the old timeline until it breaks (a gap, a 30-second silence or a restart). This is open; a mid-run break would also need a rule for what the clock correction means to idle time.
- `Reading::newest_end` and the resume point follow the newest timeline. A far-future end in an older timeline no longer makes `horarium doctor` report a recording that is still going.
- `Coalescer::timeline_at` stays the position on the current timeline, without the limit, because "forget the last N minutes" uses it as the end of the range to delete and records a gap there.
- The default of 24 hours is not measured. Pauses and clock corrections of an hour, such as a daylight saving mistake or a time zone typed into the clock, stay below it and keep the behavior of ADR-0013.
- A restart during a pause after the clock was set back beyond the limit puts records on paused time, as ADR-0013 said for any restart; the limit does not change that.

## Alternatives considered

- **A plain lower bound on the position, no timeline.** The run would start at the system time and overlap stored spans that lie ahead. Rejected: it breaks the no-overlap invariant on disk.
- **Clip the new spans to the time free of old ones.** Rejected: the new run would be hidden for as long as the old records reach ahead, which is the pin again.
- **The lower timeline wins.** Rejected as above: bogus records would hide real ones.
- **A limit in the store.** Rejected in ADR-0010: the coalescer's own position pins runs without a restart.
- **A lead of one hour.** Rejected: the pause and forget tests of ADR-0013 move the clock back by that much and expect the pin.
- **A generated id (a random or time-based one) instead of a counter.** Rejected: an order is needed to say which timeline wins, and the counter gives it.
