//! Helpers shared by the coalescer tests. Times are seconds after an arbitrary
//! synthetic origin; both clocks agree unless a test says otherwise.

#![allow(dead_code)] // each test binary uses its own subset

use std::time::Duration;

use horarium_collector_api::{
    AppRef, Coalescer, Input, MonotonicInstant, PresenceState, RawSpan, ReportedState, Signals,
    Snapshot,
};
use horarium_model::{Timestamp, UtcInstant, Zone};

pub const ORIGIN: i64 = 1_800_000_000;

pub fn instant(seconds: i64) -> UtcInstant {
    UtcInstant::from_second(ORIGIN + seconds).expect("in range")
}

pub fn utc(seconds: i64) -> Timestamp {
    Timestamp::new(instant(seconds), Zone::fixed(0).expect("valid offset"))
}

pub fn mono(seconds: u64) -> MonotonicInstant {
    MonotonicInstant::new(Duration::from_secs(seconds))
}

pub fn snapshot(seconds: u64, title: &str) -> Snapshot {
    Snapshot {
        at: utc(i64::try_from(seconds).expect("small")),
        mono: mono(seconds),
        idle_for: Duration::ZERO,
        app: AppRef {
            bundle_id: "com.example.editor".to_owned(),
            name: "Example Editor".to_owned(),
        },
        window_title: Some(title.to_owned()),
        document: None,
        url: None,
        method_field: None,
        state: ReportedState::Active,
        signals: Signals::default(),
        private: false,
    }
}

/// A snapshot taken `idle` seconds after the last input.
pub fn quiet(seconds: u64, title: &str, idle: u64) -> Snapshot {
    Snapshot {
        idle_for: Duration::from_secs(idle),
        ..snapshot(seconds, title)
    }
}

pub fn locked(seconds: u64, state: PresenceState) -> Snapshot {
    let state = match state {
        PresenceState::Locked => ReportedState::Locked,
        PresenceState::Asleep => ReportedState::Asleep,
        other => panic!("not a state a collector reports away: {other:?}"),
    };
    Snapshot {
        state,
        ..snapshot(seconds, "lock screen")
    }
}

/// A gap right after an input.
pub fn gap(seconds: u64) -> Input {
    quiet_gap(seconds, 0)
}

/// A gap `idle` seconds after the last input.
pub fn quiet_gap(seconds: u64, idle: u64) -> Input {
    Input::Gap {
        at: utc(i64::try_from(seconds).expect("small")),
        mono: mono(seconds),
        idle_for: Duration::from_secs(idle),
    }
}

pub fn run(inputs: impl IntoIterator<Item = Input>) -> Vec<RawSpan> {
    let mut coalescer = Coalescer::default();
    let mut spans: Vec<RawSpan> = inputs
        .into_iter()
        .flat_map(|input| coalescer.push(input))
        .collect();
    spans.extend(coalescer.finish());
    spans
}

pub fn offset(time: UtcInstant) -> i64 {
    time.as_second() - ORIGIN
}

/// `(start, end, state, title)`; the title is empty without content.
pub fn summary(spans: &[RawSpan]) -> Vec<(i64, i64, PresenceState, String)> {
    spans
        .iter()
        .map(|raw| {
            (
                offset(raw.span.start().instant()),
                offset(raw.span.end()),
                raw.state,
                raw.content
                    .as_ref()
                    .and_then(|c| c.window_title.clone())
                    .unwrap_or_default(),
            )
        })
        .collect()
}

pub fn row(
    start: i64,
    end: i64,
    state: PresenceState,
    title: &str,
) -> (i64, i64, PresenceState, String) {
    (start, end, state, title.to_owned())
}
