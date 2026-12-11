# ADR-0013: Pause, and where a run starts

- Status: Proposed
- Date: 2026-12-10

## Context

[Architecture §5](../architecture.md#privacy-during-collection) asks for a pause for a set time ([issue #26](https://github.com/horarium/horarium/issues/26)). Under [ADR-0010](0010-snapshot-stream-and-replay.md) a new run started at the later of the system time and the end of the last span. After a system clock set back, that put the run on time that had passed unrecorded, a pause or a private window included.

## Decision

**A pause is a stage before the privacy filter.** `Pause` in `crates/collector-api` sends one `Gap` when it starts and passes nothing on until it ends. Its deadline is a reading of the snapshots' monotonic clock. Its state is not stored.

**One last position, one rule for the start of a run.** The coalescer keeps the place on the timeline of the latest snapshot or gap with its monotonic time, also across `finish()`. A run starts at the system time, but no earlier than that place plus the monotonic time since it; a monotonic time that is unknown or went backwards adds nothing. `resume_after(end)` moves the place to `end` or later, without a monotonic time, which is not persisted.

## Consequences

- Within a process the timeline never runs slower than the monotonic clock, so no span covers paused, filtered or silent time, whatever the system clock does.
- The lead of the timeline over a system clock that was set back no longer shrinks while the process runs: not at a lock, sleep or break. [Issue #56](https://github.com/horarium/horarium/issues/56) is the release.
- A restart ends a pause, and keeps only the end of the stored spans. A restart during a pause after the clock was set back can still put records on paused time.
- Where the monotonic clock stops during sleep, a pause lasts that much longer, and a clock set back after a sleep can still put the next run on that time. Collectors use a clock that keeps running where the system has one.
- Another stream may count monotonic time from another origin, so it takes a new coalescer and `resume_after`.

## Alternatives considered

- **Remember only the gap that ended the last run.** Rejected: a flush before a gap, a gap that ends a broken run and a silence each need their own special case.
- **Send a gap for every withheld input.** Rejected: it does not say when the withheld time ends.
- **A deadline on the system clock.** Rejected: a clock jump would shorten or lengthen the pause.

## Amendments

- 2026-12-11: [ADR-0016](0016-timelines.md) bounds the lead of the position over the system clock. A run that would start more than 24 hours ahead starts at the system time in a new timeline. The consequences above that the lead does not shrink and that no span covers paused, filtered or silent time now hold within one timeline, and for a lead within the limit.
