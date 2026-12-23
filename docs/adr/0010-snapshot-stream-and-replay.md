# ADR-0010: Snapshot stream, span coalescing and the replay format

- Status: Proposed
- Date: 2026-12-08

## Context

[Architecture §5](../architecture.md#5-collection-on-macos) gives the collector interface and says that a span closes on any field change, idle, sleep and lock, and that idle time starts at the last input. Implementing it ([issue #3](https://github.com/horarium/horarium/issues/3)) showed what it leaves open:

- the snapshot had no way to say when the last input was;
- a window can change by itself after the last input, so a span that has already closed can turn out to be idle, and raw spans are immutable (I2);
- a snapshot dropped by a privacy filter would let the previous span run over the dropped time;
- the system clock and the monotonic clock disagree, and the monotonic one can stop during sleep.

The replay file is a data format, and every core test depends on it.

## Decision

**The collector reports facts, the core applies policy.** Each snapshot and gap carries `idle_for`, the time since the last input. Collectors report `Active`, `Locked` or `Asleep`; the type has no idle state, so a collector cannot report one. The coalescer applies the idle threshold and the rule that a call or a full-screen video is not idle, and produces `Idle`.

**A span is released only when it is settled.** The coalescer holds closed stretches until later input is seen, idleness is declared, or a lock, sleep or break ends them. On idle, everything held after the last input becomes `Idle`. Released spans never change. Idle ends at the first snapshot that shows input: the `Active` piece starts at that snapshot's time, not at its time minus `idle_for`. The error is at most one reporting interval of active time labeled idle, and the core can remove it later without changing the interface.

**Dropped time is explicit.** The stream carries a `Gap` input. A privacy filter or a pause that withholds a snapshot sends a gap in its place. Nothing is recorded until the next snapshot.

**Non-active time is recorded.** `Idle` spans keep what was in front, so that a later interpretation can still use it. `Locked` and `Asleep` spans carry no application, title, path or URL. A hole between spans means that nothing was recorded.

**One timeline per run.** A run is anchored to the system clock and advanced by the monotonic clock, so adjacent spans meet exactly. A silence over 30 seconds while active, a monotonic clock going backwards, or a system clock jumping more than 2 seconds ahead ends the run at the last observation. A system clock set back is ignored until the next run, which does not start before the previous span ended; after a restart the store passes that end to the coalescer. While locked or asleep, silence is expected and covered up to the system time of the next input. A locked Mac can sleep without reporting `Asleep`, and its monotonic clock then stops; the coalescer cannot tell that from a forward jump of the system clock, so a jump while locked or asleep lengthens the non-active span and is not treated as a break.

**Replay format version 1** is JSON Lines with a header, described in [`docs/formats/replay.md`](../formats/replay.md). The version is one integer; unknown versions, fields and record types are rejected.

## Consequences

- The idle threshold is a core setting, testable on Linux from recorded streams (I6).
- A collector must report at least every 5 seconds while active, idle or not, as the 5-second loss limit of architecture §1 requires. The coalescer tolerates 30.
- "The open span" of architecture §5 is in fact the unreleased tail, which can hold several spans, up to about the idle threshold long. The store must checkpoint all of it to keep the 5-second loss limit, and may rewrite what it checkpointed until the span is released; I2 applies to released spans. After a crash, the checkpointed tail is released as stored: nothing is lost beyond the loss limit, and nothing is back-dated. A range deletion (architecture §5, privacy) must first call `finish()` on the running coalescer, so that `unreleased()` and later releases cannot bring deleted time back.
- After the system clock is set back, recorded times run ahead of it until a lock, sleep or break long enough for the clock to catch up. A clock that was far in the future leaves records there, and because the store passes the end of the latest span to the coalescer after a restart (`resume_after`), the later runs stay behind that end across restarts too.
- A new field in the replay format takes a new version.
- Open: a lock or display sleep that comes before the idle threshold closes the span at that moment, as §5 says, so the time between the last input and the lock counts as active.
- The store ([issue #4](https://github.com/horarium/horarium/issues/4)) passes the end of the latest stored span to `resume_after` unchanged and applies no bound. A bound there could not work, because the coalescer's own floor pins later runs the same way without a restart. The bound belongs in the coalescer, at the start of a run, and what it starts must be a new timeline: a run placed before stored spans of the same timeline would overlap them (architecture §7). This is [issue #56](https://github.com/horarium/horarium/issues/56), which also sets the limit. Until then a person releases the pin by deleting the time range of the future records: after a deletion the floor comes from what is left.
- The store writes the released spans and the whole tail in one transaction on every input, so while active the 5-second loss limit holds as long as the collector reports that often. A locked or asleep stretch gets its length from the next input, so a crash before that input loses it. The store owns the coalescer, so a range deletion cannot skip `finish()`.
- Open: the 30-second and 2-second limits are not measured. The macOS collector work checks them.

## Alternatives considered

- **The collector detects idle and sends the time of the last input.** Less in each snapshot. Rejected: the policy would live in platform code, and the core could not tell when a closed span is settled.
- **Back-date only the open span.** No holding back. Rejected: an application that retitles itself (a build log, an unread counter) would count as work up to the full threshold after the person left, and immutable records could not be corrected.
- **Release spans at once and amend them later.** Rejected: it breaks the immutability of raw records (I2).
- **Drop filtered snapshots silently.** Rejected: the previous span would cover private time.
- **Take both ends of every span from the system clock.** Simpler. Rejected: clock adjustments would create overlaps and change durations.
- **Ignore unknown fields in replay files.** Allows additions without a new version. Rejected: a misspelled field would replay differently without an error.

## Amendments

- 2026-12-10: [ADR-0012](0012-privacy-filter.md) adds `Snapshot.private`, lets `url` carry what the privacy filter then removes, and replaces replay format version 1 with version 2.
- 2026-12-10: [ADR-0013](0013-pause-and-run-start.md) adds the pause and changes where a run starts: no earlier than the last position plus the monotonic time since it. The consequence above that recorded times run ahead only until a lock, sleep or break is long enough for the system clock to catch up no longer holds while the process runs. Nor, within a process, does the open item that a stored end far ahead collapses the unrecorded time between runs: that time keeps its monotonic length, and only the time before the first run after a restart collapses. The missing limit stays open (issue #56).
- 2026-12-11: [ADR-0016](0016-timelines.md) bounds the lead: a run that would start more than `max_lead` (24 hours) ahead of the system clock starts at the system time in a new timeline, and reads show the higher timeline where two cover the same instant. The consequences above that a far-future record pins later runs, and the open item for issue #56, no longer hold; the store still passes the end of the newest timeline to `resume_after`, now with its number. "The timeline" in this ADR means the position within a run.
- 2026-12-17: [ADR-0019](0019-ax-field-method.md) adds `Snapshot.method_field` and replaces replay format version 2 with version 3.
