//! Properties of the timeline under pauses, gaps, flushes, silences, restarts
//! and a system clock that jumps (ADR-0013).
//!
//! Where a run lies depends on earlier jumps, which no test can name, so the
//! properties compare distances on the timeline with monotonic distances. Every
//! snapshot has its own title, which ties a span to its snapshot.

mod support;

use std::time::Duration;

use horarium_collector_api::{Coalescer, Input, Moment, Pause, PresenceState, RawSpan, Timeline};
use horarium_model::UtcInstant;
use proptest::prelude::*;
use support::{locked, mono, offset, quiet, summary, utc};

#[derive(Clone, Copy, Debug)]
enum Op {
    Snapshot,
    Locked,
    Asleep,
    Gap,
    Finish,
    /// For so many seconds.
    Pause(u64),
    PauseIndefinitely,
    Resume,
    /// The monotonic clock starts again from an earlier origin.
    MonotonicBackwards,
}

#[derive(Clone, Copy, Debug)]
struct Step {
    seconds: u64,
    /// Added to the error of the system clock, which accumulates.
    jump: i64,
    idle_for: u64,
    op: Op,
}

fn step() -> impl Strategy<Value = Step> {
    (
        prop_oneof![6 => 0..8u64, 1 => 0..400u64],
        prop_oneof![8 => Just(0i64), 1 => -7200..7200i64],
        prop_oneof![5 => Just(0u64), 1 => 0..600u64],
        prop_oneof![
            16 => Just(Op::Snapshot),
            1 => Just(Op::Locked),
            1 => Just(Op::Asleep),
            1 => Just(Op::Gap),
            1 => Just(Op::Finish),
            1 => (1..600u64).prop_map(Op::Pause),
            1 => Just(Op::PauseIndefinitely),
            1 => Just(Op::Resume),
            1 => Just(Op::MonotonicBackwards),
        ],
    )
        .prop_map(|(seconds, jump, idle_for, op)| Step {
            seconds,
            jump,
            idle_for,
            op,
        })
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    prop::collection::vec(step(), 0..60)
}

/// The monotonic clock of a snapshot: which origin, and the reading.
#[derive(Clone, Copy)]
struct Taken {
    epoch: u32,
    mono: u64,
}

struct PauseStart {
    taken: Taken,
    /// How many spans the pause's gap had settled, all of them.
    settled: usize,
}

#[derive(Default)]
struct Run {
    /// What reached the coalescer, and `None` for each `finish()`.
    inputs: Vec<Option<Input>>,
    spans: Vec<RawSpan>,
    /// By title.
    taken: Vec<Taken>,
    pauses: Vec<PauseStart>,
}

impl Run {
    fn push(&mut self, coalescer: &mut Coalescer, input: Input) {
        self.inputs.push(Some(input.clone()));
        self.spans.extend(coalescer.push(input));
    }
}

fn drive(steps: &[Step]) -> Run {
    let mut coalescer = Coalescer::default();
    let mut pause = Pause::default();
    let mut run = Run::default();
    let (mut now, mut error, mut epoch) = (0u64, 0i64, 0u32);
    for step in steps {
        now += step.seconds;
        error += step.jump;
        // Each new origin lies further back than a whole run lasts.
        let reading = |epoch: u32| 10_000_000 - 100_000 * u64::from(epoch) + now;
        let at = utc(i64::try_from(now).expect("small") + error);
        let title = run.taken.len().to_string();
        let mut snapshot = match step.op {
            Op::Snapshot => quiet(now, &title, step.idle_for),
            Op::Locked => locked(now, PresenceState::Locked),
            Op::Asleep => locked(now, PresenceState::Asleep),
            Op::Gap => {
                let gap = Input::Gap {
                    at,
                    mono: mono(reading(epoch)),
                    idle_for: Duration::from_secs(step.idle_for),
                };
                if let Some(input) = pause.apply(gap) {
                    run.push(&mut coalescer, input);
                }
                continue;
            }
            Op::Finish => {
                run.inputs.push(None);
                run.spans.extend(coalescer.finish());
                continue;
            }
            Op::Pause(_) | Op::PauseIndefinitely => {
                let moment = Moment {
                    at,
                    mono: mono(reading(epoch)),
                    idle_for: Duration::from_secs(step.idle_for),
                };
                let gap = match step.op {
                    Op::Pause(length) => pause.pause_until(moment, mono(reading(epoch) + length)),
                    _ => pause.pause_indefinitely(moment),
                };
                run.push(&mut coalescer, gap);
                run.pauses.push(PauseStart {
                    taken: Taken {
                        epoch,
                        mono: reading(epoch),
                    },
                    settled: run.spans.len(),
                });
                continue;
            }
            Op::Resume => {
                pause.resume(mono(reading(epoch)));
                continue;
            }
            Op::MonotonicBackwards => {
                epoch += 1;
                continue;
            }
        };
        snapshot.at = at;
        snapshot.mono = mono(reading(epoch));
        snapshot.idle_for = Duration::from_secs(step.idle_for);
        if matches!(step.op, Op::Snapshot) {
            run.taken.push(Taken {
                epoch,
                mono: reading(epoch),
            });
        }
        if let Some(input) = pause.apply(snapshot.into()) {
            run.push(&mut coalescer, input);
        }
    }
    run.spans.extend(coalescer.finish());
    run
}

/// The first span of every recorded snapshot, which starts where the snapshot
/// was placed, with the position of that span among all of them.
fn placed(run: &Run) -> Vec<(usize, &RawSpan, Taken)> {
    let mut last = None;
    run.spans
        .iter()
        .enumerate()
        .filter_map(|(position, raw)| {
            let title = raw.content.as_ref()?.window_title.as_deref()?;
            let index: usize = title.parse().expect("a number");
            (last.replace(index) != Some(index)).then(|| (position, raw, run.taken[index]))
        })
        .collect()
}

fn seconds(from: UtcInstant, to: UtcInstant) -> i64 {
    offset(to) - offset(from)
}

fn since(earlier: u64, later: u64) -> i64 {
    i64::try_from(later - earlier).expect("small")
}

proptest! {
    #[test]
    fn spans_never_overlap(steps in steps()) {
        let run = drive(&steps);
        for pair in run.spans.windows(2) {
            prop_assert!(pair[0].span.end() <= pair[1].span.start().instant(), "{:?}", summary(&run.spans));
        }
    }

    /// The timeline never runs slower than the monotonic clock.
    #[test]
    fn spans_are_at_least_their_monotonic_distance_apart(steps in steps()) {
        let run = drive(&steps);
        for pair in placed(&run).windows(2) {
            let ((_, a, from), (_, b, to)) = (pair[0], pair[1]);
            if from.epoch == to.epoch {
                let apart = seconds(a.span.start().instant(), b.span.start().instant());
                prop_assert!(apart >= since(from.mono, to.mono), "{:?}", summary(&run.spans));
            }
        }
    }

    /// The time withheld by a pause keeps at least its monotonic length, so no
    /// span covers it.
    #[test]
    fn no_span_covers_paused_time(steps in steps()) {
        let run = drive(&steps);
        let placed = placed(&run);
        for pause in &run.pauses {
            let Some(end) = run.spans[..pause.settled].last().map(|raw| raw.span.end()) else {
                continue;
            };
            // The pause starts after everything recorded before it, and no
            // closer to an earlier snapshot than on the monotonic clock: after
            // a silence that is later than the last recorded end.
            let from = placed
                .iter()
                .filter(|(position, _, taken)| *position < pause.settled && taken.epoch == pause.taken.epoch)
                .map(|(_, raw, taken)| offset(raw.span.start().instant()) + since(taken.mono, pause.taken.mono))
                .fold(offset(end), i64::max);
            for (position, raw, taken) in &placed {
                if *position >= pause.settled && taken.epoch == pause.taken.epoch {
                    let after = offset(raw.span.start().instant()) - from;
                    prop_assert!(after >= since(pause.taken.mono, taken.mono), "{:?}", summary(&run.spans));
                }
            }
        }
    }

    /// A new process that is told where the stored spans end does not overlap
    /// them.
    #[test]
    fn a_restart_does_not_overlap_stored_spans(steps in steps(), split in any::<prop::sample::Index>()) {
        let inputs = drive(&steps).inputs;
        let (before, after) = inputs.split_at(split.index(inputs.len() + 1));
        let feed = |coalescer: &mut Coalescer, inputs: &[Option<Input>]| {
            let mut spans: Vec<RawSpan> = inputs
                .iter()
                .flat_map(|input| match input {
                    Some(input) => coalescer.push(input.clone()),
                    None => coalescer.finish(),
                })
                .collect();
            spans.extend(coalescer.finish());
            spans
        };
        let stored = feed(&mut Coalescer::default(), before);
        if let Some(end) = stored.last().map(|raw| raw.span.end()) {
            let resumed = feed(&mut Coalescer::default().resume_after(Timeline::default(), end), after);
            for raw in &resumed {
                prop_assert!(raw.span.start().instant() >= end, "{:?}", summary(&resumed));
            }
        }
    }
}
