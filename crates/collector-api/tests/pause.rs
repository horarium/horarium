mod support;

use std::time::Duration;

use horarium_collector_api::{
    Coalescer, Input, Moment, Pause, PresenceState, RawSpan, ReportedState,
};
use support::{gap, locked, mono, quiet, row, snapshot, summary, utc};

const ACTIVE: PresenceState = PresenceState::Active;

/// The moment `seconds` after the origin, `idle` seconds after the last input.
fn moment(seconds: u64, idle: u64) -> Moment {
    Moment {
        at: utc(i64::try_from(seconds).expect("small")),
        mono: mono(seconds),
        idle_for: Duration::from_secs(idle),
    }
}

/// The collector and the person at the menu bar, in front of one coalescer.
#[derive(Default)]
struct Recorder {
    pause: Pause,
    coalescer: Coalescer,
    spans: Vec<RawSpan>,
}

impl Recorder {
    fn push(&mut self, input: impl Into<Input>) {
        if let Some(input) = self.pause.apply(input.into()) {
            self.spans.extend(self.coalescer.push(input));
        }
    }

    /// A snapshot every 5 seconds of `from..=to`.
    fn poll(&mut self, from: u64, to: u64, title: &str) {
        for t in (from..=to).step_by(5) {
            self.push(snapshot(t, title));
        }
    }

    fn pause_until(&mut self, now: Moment, deadline: u64) {
        let gap = self.pause.pause_until(now, mono(deadline));
        self.spans.extend(self.coalescer.push(gap));
    }

    fn pause_indefinitely(&mut self, now: Moment) {
        let gap = self.pause.pause_indefinitely(now);
        self.spans.extend(self.coalescer.push(gap));
    }

    fn finish(mut self) -> Vec<(i64, i64, PresenceState, String)> {
        self.spans.extend(self.coalescer.finish());
        summary(&self.spans)
    }
}

#[test]
fn a_pause_closes_the_span_and_ends_at_its_deadline() {
    let mut r = Recorder::default();
    r.poll(0, 10, "a");
    r.pause_until(moment(12, 0), 100);
    r.poll(15, 120, "b");
    assert_eq!(
        r.finish(),
        [row(0, 12, ACTIVE, "a"), row(100, 120, ACTIVE, "b")]
    );
}

#[test]
fn a_manual_resume_ends_a_pause_before_its_deadline() {
    let mut r = Recorder::default();
    r.poll(0, 10, "a");
    r.pause_until(moment(10, 0), 600);
    r.poll(15, 60, "private");
    r.pause.resume(mono(62));
    r.poll(65, 80, "a");
    assert_eq!(
        r.finish(),
        [row(0, 10, ACTIVE, "a"), row(65, 80, ACTIVE, "a")]
    );
}

#[test]
fn an_indefinite_pause_lasts_until_resumed() {
    let mut r = Recorder::default();
    r.poll(0, 10, "a");
    r.pause_indefinitely(moment(10, 0));
    r.poll(15, 100_000, "private");
    r.push(gap(100_001));
    r.pause.resume(mono(100_002));
    r.poll(100_005, 100_010, "a");
    assert_eq!(
        r.finish(),
        [row(0, 10, ACTIVE, "a"), row(100_005, 100_010, ACTIVE, "a")]
    );
}

#[test]
fn a_snapshot_read_before_the_resume_stays_withheld() {
    let mut r = Recorder::default();
    r.poll(0, 10, "a");
    r.pause_indefinitely(moment(10, 0));
    r.pause.resume(mono(62));
    r.push(snapshot(60, "private"));
    r.poll(65, 70, "a");
    assert_eq!(
        r.finish(),
        [row(0, 10, ACTIVE, "a"), row(65, 70, ACTIVE, "a")]
    );
}

#[test]
fn a_pause_after_a_silence_and_a_clock_set_back_is_not_covered() {
    let mut r = Recorder::default();
    r.poll(0, 10, "a");
    let mut now = moment(100, 0);
    now.at = utc(100 - 3600);
    r.pause_until(now, 700);
    for t in (700..=710).step_by(5) {
        let mut s = snapshot(t, "b");
        s.at = utc(i64::try_from(t).expect("small") - 3600);
        r.push(s);
    }
    assert_eq!(
        r.finish(),
        [row(0, 10, ACTIVE, "a"), row(700, 710, ACTIVE, "b")]
    );
}

#[test]
fn a_pause_after_a_flush_and_a_clock_set_back_is_not_covered() {
    let mut r = Recorder::default();
    r.poll(0, 10, "a");
    r.spans.extend(r.coalescer.finish());
    let mut now = moment(100, 0);
    now.at = utc(100 - 3600);
    r.pause_until(now, 700);
    for t in (700..=710).step_by(5) {
        let mut s = snapshot(t, "b");
        s.at = utc(i64::try_from(t).expect("small") - 3600);
        r.push(s);
    }
    assert_eq!(
        r.finish(),
        [row(0, 10, ACTIVE, "a"), row(700, 710, ACTIVE, "b")]
    );
}

#[test]
fn flushing_during_a_pause_keeps_the_paused_time_uncovered() {
    let mut r = Recorder::default();
    r.poll(0, 10, "a");
    r.pause_until(moment(10, 0), 610);
    r.spans.extend(r.coalescer.finish());
    for t in (610..=620).step_by(5) {
        let mut s = snapshot(t, "b");
        s.at = utc(i64::try_from(t).expect("small") - 3600);
        r.push(s);
    }
    assert_eq!(
        r.finish(),
        [row(0, 10, ACTIVE, "a"), row(610, 620, ACTIVE, "b")]
    );
}

#[test]
fn a_second_pause_replaces_the_end_of_the_first() {
    let mut r = Recorder::default();
    r.poll(0, 10, "a");
    r.pause_indefinitely(moment(10, 0));
    r.pause_until(moment(20, 0), 40);
    r.poll(25, 50, "a");
    assert_eq!(
        r.finish(),
        [row(0, 10, ACTIVE, "a"), row(40, 50, ACTIVE, "a")]
    );
}

#[test]
fn a_pause_while_idle_keeps_the_idle_time_before_it() {
    let mut r = Recorder::default();
    for t in (0..=300).step_by(5) {
        r.push(quiet(t, "a", t));
    }
    r.pause_until(moment(302, 302), 400);
    r.push(quiet(400, "a", 400));
    r.push(quiet(405, "a", 405));
    assert_eq!(
        r.finish(),
        [
            row(0, 302, PresenceState::Idle, "a"),
            row(400, 405, PresenceState::Idle, "a"),
        ]
    );
}

#[test]
fn sleep_does_not_end_a_pause() {
    let mut r = Recorder::default();
    r.poll(0, 10, "a");
    r.pause_until(moment(10, 0), 600);
    r.push(locked(20, PresenceState::Asleep));
    r.poll(300, 310, "private");
    r.push(locked(320, PresenceState::Asleep));
    r.poll(600, 610, "b");
    assert_eq!(
        r.finish(),
        [row(0, 10, ACTIVE, "a"), row(600, 610, ACTIVE, "b")]
    );
}

#[test]
fn a_deadline_passed_during_sleep_ends_the_pause_at_the_first_snapshot_after_wake() {
    let mut r = Recorder::default();
    r.poll(0, 10, "a");
    r.pause_until(moment(10, 0), 600);
    r.push(locked(20, PresenceState::Asleep));
    let mut wake = locked(3600, PresenceState::Locked);
    wake.state = ReportedState::Active;
    wake.window_title = Some("b".to_owned());
    r.push(wake);
    r.push(snapshot(3605, "b"));
    assert_eq!(
        r.finish(),
        [row(0, 10, ACTIVE, "a"), row(3600, 3605, ACTIVE, "b")]
    );
}

#[test]
fn a_pause_before_the_first_snapshot_is_not_covered_either() {
    let mut r = Recorder::default();
    r.pause_until(moment(10, 0), 610);
    for t in (610..=620).step_by(5) {
        let mut s = snapshot(t, "a");
        s.at = utc(i64::try_from(t).expect("small") - 3600);
        r.push(s);
    }
    assert_eq!(r.finish(), [row(610, 620, ACTIVE, "a")]);
}

/// Snapshots every 5 seconds around a pause of 10 minutes from 10 s on. From
/// 300 s on the system clock is off by `jump` seconds.
fn ten_minutes_with_a_clock_jump(jump: i64) -> Vec<(i64, i64, PresenceState, String)> {
    let mut r = Recorder::default();
    r.poll(0, 10, "a");
    r.pause_until(moment(10, 0), 610);
    for t in (15..=630).step_by(5) {
        let mut s = snapshot(t, "b");
        if t >= 300 {
            s.at = utc(i64::try_from(t).expect("small") + jump);
        }
        r.push(s);
    }
    r.finish()
}

#[test]
fn a_clock_set_forward_does_not_shorten_a_pause() {
    assert_eq!(
        ten_minutes_with_a_clock_jump(3600),
        [
            row(0, 10, ACTIVE, "a"),
            row(610 + 3600, 630 + 3600, ACTIVE, "b")
        ]
    );
}

#[test]
fn a_clock_set_back_does_not_lengthen_a_pause_or_cover_it() {
    assert_eq!(
        ten_minutes_with_a_clock_jump(-3600),
        [row(0, 10, ACTIVE, "a"), row(610, 630, ACTIVE, "b")]
    );
}
