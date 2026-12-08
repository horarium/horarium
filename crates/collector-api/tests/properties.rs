mod support;

use std::time::Duration;

use horarium_collector_api::{Input, PresenceState, RawSpan};
use proptest::prelude::*;
use support::{gap, locked, offset, quiet, run, snapshot, utc};

#[derive(Clone, Copy, Debug)]
enum Kind {
    Snapshot,
    Locked,
    Asleep,
    Gap,
}

#[derive(Clone, Debug)]
struct Event {
    step: u64,
    wall_error: i64,
    kind: Kind,
    title: u8,
    idle_for: u64,
}

fn event() -> impl Strategy<Value = Event> {
    (
        0..50u64,
        prop_oneof![8 => Just(0i64), 1 => -3600..3600i64],
        prop_oneof![
            12 => Just(Kind::Snapshot),
            1 => Just(Kind::Locked),
            1 => Just(Kind::Asleep),
            1 => Just(Kind::Gap),
        ],
        0..3u8,
        prop_oneof![3 => Just(0u64), 1 => 0..600u64],
    )
        .prop_map(|(step, wall_error, kind, title, idle_for)| Event {
            step,
            wall_error,
            kind,
            title,
            idle_for,
        })
}

fn inputs(events: &[Event]) -> Vec<Input> {
    let mut now = 0;
    events
        .iter()
        .map(|event| {
            now += event.step;
            let wall = utc(i64::try_from(now).expect("small") + event.wall_error);
            let mut s = match event.kind {
                Kind::Gap => {
                    return Input::Gap {
                        at: wall,
                        mono: support::mono(now),
                        idle_for: Duration::from_secs(event.idle_for),
                    };
                }
                Kind::Snapshot => snapshot(now, &event.title.to_string()),
                Kind::Locked => locked(now, PresenceState::Locked),
                Kind::Asleep => locked(now, PresenceState::Asleep),
            };
            s.at = wall;
            s.idle_for = Duration::from_secs(event.idle_for);
            s.into()
        })
        .collect()
}

/// The state of every second of a continuous one-window stream.
fn states(spans: &[RawSpan]) -> Vec<PresenceState> {
    spans
        .iter()
        .flat_map(|raw| {
            let start = offset(raw.span.start().instant());
            (start..offset(raw.span.end())).map(|_| raw.state)
        })
        .collect()
}

proptest! {
    #[test]
    fn spans_are_ordered_and_never_overlap(events in prop::collection::vec(event(), 0..80)) {
        let spans = run(inputs(&events));
        for raw in &spans {
            prop_assert!(raw.span.start().instant() < raw.span.end());
            let away = matches!(raw.state, PresenceState::Locked | PresenceState::Asleep);
            prop_assert_eq!(raw.content.is_none(), away);
        }
        for pair in spans.windows(2) {
            prop_assert!(pair[0].span.end() <= pair[1].span.start().instant());
        }
    }

    /// Polled every second, with the titles changing on their own: second `s`
    /// is idle exactly when it lies in a stretch without input that was seen
    /// to reach the threshold, and nothing is lost or counted twice.
    #[test]
    fn idle_time_matches_the_definition(
        // `(seconds until the next input, window title)`
        pauses in prop::collection::vec((1..400u64, 0..3u8), 1..12),
        retitle in 1..90u64,
    ) {
        let threshold = 180;
        let mut input_times = vec![0u64];
        for (pause, _) in &pauses {
            input_times.push(input_times.last().expect("not empty") + pause);
        }
        let end = *input_times.last().expect("not empty");

        let mut last_input = 0;
        let polled: Vec<Input> = (0..=end)
            .map(|t| {
                if input_times.contains(&t) {
                    last_input = t;
                }
                quiet(t, &(t / retitle % 3).to_string(), t - last_input).into()
            })
            .collect();

        let mut expected = Vec::new();
        for pair in input_times.windows(2) {
            // The last poll that still sees no input is one second before the
            // next input. The final stretch also ends with an input.
            let idle = pair[1] - 1 - pair[0] >= threshold;
            let state = if idle { PresenceState::Idle } else { PresenceState::Active };
            expected.extend((pair[0]..pair[1]).map(|_| state));
        }

        let spans = run(polled);
        for pair in spans.windows(2) {
            prop_assert_eq!(pair[0].span.end(), pair[1].span.start().instant());
        }
        prop_assert_eq!(states(&spans), expected);
    }

    #[test]
    fn a_gap_never_records_time_after_itself(before in 1..30u64, silence in 1..30u64) {
        let spans = run([
            snapshot(0, "a").into(),
            gap(before),
            snapshot(before + silence, "a").into(),
        ]);
        prop_assert_eq!(spans.len(), 1);
        prop_assert_eq!(offset(spans[0].span.end()), i64::try_from(before).expect("small"));
    }
}
