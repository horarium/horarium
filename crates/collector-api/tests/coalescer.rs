mod support;

use horarium_collector_api::{Coalescer, Input, PresenceState, Signals, Snapshot, Timeline};
use horarium_model::{Timestamp, Zone};
use support::{gap, instant, locked, quiet, quiet_gap, row, run, snapshot, summary};

use PresenceState::{Active, Asleep, Idle, Locked};

/// Polls every ten seconds from `from` to `to` inclusive, with the last input
/// at `last_input`.
fn poll(from: u64, to: u64, title: &str, last_input: u64) -> impl Iterator<Item = Input> {
    (from..=to)
        .step_by(10)
        .map(move |t| quiet(t, title, t.saturating_sub(last_input)).into())
}

fn typing(from: u64, to: u64, title: &str) -> impl Iterator<Item = Input> {
    (from..=to)
        .step_by(10)
        .map(move |t| snapshot(t, title).into())
}

#[test]
fn identical_snapshots_coalesce_and_a_field_change_closes_the_span() {
    let spans = run(typing(0, 20, "a").chain(typing(30, 50, "b")));
    assert_eq!(
        summary(&spans),
        [row(0, 30, Active, "a"), row(30, 50, Active, "b")]
    );
}

#[test]
fn every_field_of_a_snapshot_closes_the_span() {
    let base = snapshot(0, "a");
    let edits: [fn(&mut Snapshot); 9] = [
        |s| s.app.bundle_id.push('x'),
        |s| s.app.name.push('x'),
        |s| s.window_title = None,
        |s| s.document = Some("/synthetic/file.txt".into()),
        |s| s.url = Some("https://example.com/page".parse().expect("valid")),
        |s| s.method_field = Some("a project".to_owned()),
        |s| s.signals.call = true,
        |s| s.signals.fullscreen_video = true,
        |s| s.at = Timestamp::new(s.at.instant(), Zone::fixed(3600).expect("valid")),
    ];
    for (index, change) in edits.iter().enumerate() {
        let mut changed = snapshot(10, "a");
        change(&mut changed);
        let mut end = changed.clone();
        end.at = Timestamp::new(instant(20), changed.at.zone().clone());
        end.mono = support::mono(20);
        let spans = run([base.clone().into(), changed.into(), end.into()]);
        assert_eq!(spans.len(), 2, "change {index}");
        assert_eq!(spans[0].span.end(), instant(10), "change {index}");
        assert_eq!(
            spans[1].span.start().instant(),
            instant(10),
            "change {index}"
        );
    }
}

#[test]
fn idle_ends_the_span_at_the_last_input_not_at_detection() {
    // Input stops at 60 s; idleness is detected at 240 s.
    let spans = run(typing(0, 60, "a").chain(poll(70, 400, "a", 60)));
    assert_eq!(
        summary(&spans),
        [row(0, 60, Active, "a"), row(60, 400, Idle, "a")]
    );
}

#[test]
fn a_window_that_changes_by_itself_after_the_last_input_is_idle() {
    let spans = run(typing(0, 60, "a")
        .chain(poll(70, 100, "a", 60))
        .chain(poll(110, 150, "spinner", 60))
        .chain(poll(160, 250, "done", 60)));
    assert_eq!(
        summary(&spans),
        [
            row(0, 60, Active, "a"),
            row(60, 110, Idle, "a"),
            row(110, 160, Idle, "spinner"),
            row(160, 250, Idle, "done"),
        ]
    );
}

#[test]
fn a_closed_span_is_held_until_it_cannot_turn_idle() {
    let mut coalescer = Coalescer::default();
    for input in typing(0, 60, "a").chain(poll(70, 90, "a", 60)) {
        assert_eq!(coalescer.push(input), []);
    }
    // The title changes without input: "a" may still turn out to be idle.
    assert_eq!(coalescer.push(quiet(100, "b", 40).into()), []);
    assert_eq!(summary(&coalescer.unreleased()), [row(0, 100, Active, "a")]);
    // Input after the change settles it.
    let released = coalescer.push(snapshot(110, "b").into());
    assert_eq!(summary(&released), [row(0, 100, Active, "a")]);
    assert_eq!(
        summary(&coalescer.unreleased()),
        [row(100, 110, Active, "b")]
    );
}

#[test]
fn activity_resumes_after_idle() {
    let spans = run(typing(0, 60, "a")
        .chain(poll(70, 300, "a", 60))
        .chain(typing(310, 330, "a")));
    assert_eq!(
        summary(&spans),
        [
            row(0, 60, Active, "a"),
            row(60, 310, Idle, "a"),
            row(310, 330, Active, "a"),
        ]
    );
}

#[test]
fn a_pause_shorter_than_the_threshold_stays_active() {
    let spans = run(typing(0, 60, "a")
        .chain(poll(70, 230, "a", 60))
        .chain(typing(240, 250, "a")));
    assert_eq!(summary(&spans), [row(0, 250, Active, "a")]);
}

#[test]
fn a_call_or_a_video_is_not_idle() {
    for signals in [
        Signals {
            call: true,
            ..Signals::default()
        },
        Signals {
            fullscreen_video: true,
            ..Signals::default()
        },
    ] {
        let inputs = (0..=600).step_by(10).map(|t| {
            Input::from(Snapshot {
                signals,
                ..quiet(t, "meeting", t)
            })
        });
        // The signal goes away at 610 s; the threshold counts from there.
        let spans = run(inputs.chain(poll(610, 900, "meeting", 0)));
        assert_eq!(
            summary(&spans),
            [
                row(0, 610, Active, "meeting"),
                row(610, 900, Idle, "meeting"),
            ]
        );
    }
}

#[test]
fn lock_and_sleep_close_the_span_and_record_no_content() {
    for state in [Locked, Asleep] {
        let spans = run(typing(0, 30, "a").chain([
            locked(40, state).into(),
            locked(50, state).into(),
            snapshot(3600, "b").into(),
            snapshot(3610, "b").into(),
        ]));
        assert_eq!(
            summary(&spans),
            [
                row(0, 40, Active, "a"),
                row(40, 3600, state, ""),
                row(3600, 3610, Active, "b"),
            ]
        );
        assert_eq!(spans[1].content, None);
    }
}

#[test]
fn idle_before_a_lock_is_back_dated() {
    let mut lock = locked(250, Locked);
    lock.idle_for = std::time::Duration::from_secs(190);
    let spans = run(typing(0, 60, "a")
        .chain(poll(70, 230, "a", 60))
        .chain([lock.into(), locked(300, Locked).into()]));
    assert_eq!(
        summary(&spans),
        [
            row(0, 60, Active, "a"),
            row(60, 250, Idle, "a"),
            row(250, 300, Locked, ""),
        ]
    );
}

#[test]
fn a_monotonic_clock_stopped_by_sleep_leaves_no_hole() {
    let mut wake = snapshot(3600, "a");
    wake.mono = support::mono(25);
    let spans = run([
        snapshot(0, "a").into(),
        locked(20, Asleep).into(),
        wake.into(),
    ]);
    assert_eq!(
        summary(&spans),
        [row(0, 20, Active, "a"), row(20, 3600, Asleep, "")]
    );
}

#[test]
fn a_clock_jump_or_a_sleep_while_locked_extends_only_the_locked_span() {
    // The monotonic clock advanced 5 s while the system clock advanced an hour:
    // the Mac slept while locked, or the system clock jumped forward. Either
    // way the time in between is non-active and covered by the lock, and the
    // active spans keep their durations.
    let mut back = snapshot(3600, "b");
    back.mono = support::mono(45);
    let mut later = snapshot(3610, "b");
    later.mono = support::mono(55);
    let spans =
        run(typing(0, 30, "a").chain([locked(40, Locked).into(), back.into(), later.into()]));
    assert_eq!(
        summary(&spans),
        [
            row(0, 40, Active, "a"),
            row(40, 3600, Locked, ""),
            row(3600, 3610, Active, "b"),
        ]
    );
}

#[test]
fn a_continuous_active_stream_has_no_gaps_or_overlaps() {
    // The system clock jitters around the monotonic one.
    let inputs = (0..100u64).map(|t| {
        let mut s = snapshot(t, if t / 7 % 2 == 0 { "a" } else { "b" });
        let jitter = if t % 3 == 0 { 400 } else { -300 };
        s.at = Timestamp::new(
            instant(i64::try_from(t).expect("small"))
                .checked_add(jiff_millis(if t == 0 { 0 } else { jitter }))
                .expect("in range"),
            s.at.zone().clone(),
        );
        Input::from(s)
    });
    let spans = run(inputs);
    assert_eq!(
        spans.first().expect("spans").span.start().instant(),
        instant(0)
    );
    for pair in spans.windows(2) {
        assert_eq!(pair[0].span.end(), pair[1].span.start().instant());
    }
    assert_eq!(spans.last().expect("spans").span.end(), instant(99));
}

fn jiff_millis(milliseconds: i64) -> jiff::SignedDuration {
    jiff::SignedDuration::from_millis(milliseconds)
}

#[test]
fn a_gap_stops_recording_until_the_next_snapshot() {
    let spans = run(typing(0, 20, "a")
        .chain([gap(30)])
        .chain(typing(100, 120, "b")));
    assert_eq!(
        summary(&spans),
        [row(0, 30, Active, "a"), row(100, 120, Active, "b")]
    );
}

#[test]
fn idle_time_before_a_gap_is_back_dated() {
    let spans = run(typing(0, 60, "a")
        .chain(poll(70, 230, "a", 60))
        .chain([quiet_gap(250, 190)]));
    assert_eq!(
        summary(&spans),
        [row(0, 60, Active, "a"), row(60, 250, Idle, "a")]
    );
}

#[test]
fn input_that_opened_a_gap_keeps_the_time_before_it_active() {
    // No input from 60 s until a click, just before the gap at 250 s, opens a
    // private window. The threshold was never reached.
    let spans = run(typing(0, 60, "a")
        .chain(poll(70, 230, "a", 60))
        .chain([quiet_gap(250, 1)]));
    assert_eq!(summary(&spans), [row(0, 250, Active, "a")]);
}

#[test]
fn a_monotonic_clock_going_backwards_while_away_breaks_the_run() {
    let mut restarted = snapshot(3600, "a");
    restarted.mono = support::mono(0);
    let spans = run([
        snapshot(0, "a").into(),
        locked(20, Locked).into(),
        locked(30, Locked).into(),
        restarted.into(),
    ]);
    assert_eq!(
        summary(&spans),
        [row(0, 20, Active, "a"), row(20, 30, Locked, "")]
    );
}

#[test]
fn a_resumed_coalescer_does_not_overlap_stored_spans() {
    let mut coalescer = Coalescer::default().resume_after(Timeline::default(), instant(100));
    assert_eq!(coalescer.push(snapshot(40, "a").into()), []);
    assert_eq!(coalescer.push(snapshot(60, "a").into()), []);
    assert_eq!(summary(&coalescer.finish()), [row(100, 120, Active, "a")]);
}

#[test]
fn idle_age_after_a_break_back_dates_the_time_before_it() {
    // Nobody touched the computer after 0 s; the collector then went silent
    // for 90 s. The first snapshot after the silence shows it.
    let titles = ["a", "b", "c", "d", "e", "f"];
    let before = titles
        .iter()
        .zip(0..)
        .map(|(title, i)| Input::from(quiet(i * 20, title, i * 20)));
    let spans = run(before.chain([quiet(190, "g", 190).into(), quiet(200, "g", 200).into()]));
    let states: Vec<_> = summary(&spans).into_iter().map(|row| row.2).collect();
    assert!(states.iter().all(|s| *s == Idle), "{spans:?}");
    assert_eq!(
        spans
            .first()
            .map(|s| support::offset(s.span.start().instant())),
        Some(0)
    );
}

#[test]
fn a_run_after_a_break_keeps_its_distance_from_the_last_one() {
    // The system clock is 45 s ahead for the first snapshot, then correct.
    let mut ahead = snapshot(0, "a");
    ahead.at = support::utc(45);
    let spans = run([
        ahead.into(),
        snapshot(1, "a").into(),
        snapshot(32, "b").into(),
        snapshot(33, "b").into(),
    ]);
    assert_eq!(
        summary(&spans),
        // Not 46: 31 s of silence passed on the monotonic clock.
        [row(45, 46, Active, "a"), row(77, 78, Active, "b")]
    );
}

#[test]
fn a_stored_end_within_the_limit_pins_the_runs_that_follow() {
    // Every run is pushed behind the stored end; the unrecorded time between
    // runs keeps its length. The default limit is 24 hours.
    let ahead = 3_600;
    let mut coalescer = Coalescer::default().resume_after(Timeline::new(4), instant(ahead));
    let mut spans: Vec<_> = typing(0, 20, "a")
        .chain(typing(200, 220, "b"))
        .flat_map(|input| coalescer.push(input))
        .collect();
    spans.extend(coalescer.finish());
    assert_eq!(
        summary(&spans),
        [
            row(ahead, ahead + 20, Active, "a"),
            row(ahead + 200, ahead + 220, Active, "b"),
        ]
    );
    assert!(spans.iter().all(|span| span.timeline == Timeline::new(4)));
}

#[test]
fn a_stored_end_beyond_the_limit_starts_a_new_timeline_at_the_system_time() {
    let far = 1_000_000;
    let mut coalescer = Coalescer::default().resume_after(Timeline::new(4), instant(far));
    let mut spans: Vec<_> = typing(0, 20, "a")
        .chain(typing(200, 220, "b"))
        .flat_map(|input| coalescer.push(input))
        .collect();
    spans.extend(coalescer.finish());
    assert_eq!(
        summary(&spans),
        [row(0, 20, Active, "a"), row(200, 220, Active, "b")]
    );
    assert!(spans.iter().all(|span| span.timeline == Timeline::new(5)));
}

#[test]
fn a_lead_of_exactly_the_limit_is_kept() {
    let limit = 86_400;
    let mut coalescer = Coalescer::default().resume_after(Timeline::default(), instant(limit));
    let mut spans: Vec<_> = typing(0, 20, "a")
        .flat_map(|input| coalescer.push(input))
        .collect();
    spans.extend(coalescer.finish());
    assert_eq!(summary(&spans), [row(limit, limit + 20, Active, "a")]);
    assert!(
        spans
            .iter()
            .all(|span| span.timeline == Timeline::default())
    );

    let mut coalescer = Coalescer::default().resume_after(Timeline::default(), instant(limit + 1));
    let mut spans: Vec<_> = typing(0, 20, "a")
        .flat_map(|input| coalescer.push(input))
        .collect();
    spans.extend(coalescer.finish());
    assert_eq!(summary(&spans), [row(0, 20, Active, "a")]);
    assert!(spans.iter().all(|span| span.timeline == Timeline::new(1)));
}

#[test]
fn a_clock_set_far_back_between_runs_starts_a_new_timeline() {
    // The clock was a week ahead; it is corrected during a silence. The run
    // before it keeps its place on the old timeline, the run after starts at
    // the corrected system time in the next one.
    let week = 7 * 86_400;
    let mut ahead = snapshot(0, "a");
    ahead.at = support::utc(week);
    let mut again = snapshot(100, "b");
    again.at = support::utc(100);
    let mut next = snapshot(101, "b");
    next.at = support::utc(101);
    let spans = run([
        ahead.into(),
        snapshot(1, "a").into(),
        again.into(),
        next.into(),
    ]);
    assert_eq!(
        summary(&spans),
        [row(week, week + 1, Active, "a"), row(100, 101, Active, "b")]
    );
    assert_eq!(spans[0].timeline, Timeline::new(0));
    assert_eq!(spans[1].timeline, Timeline::new(1));
}

#[test]
fn a_run_after_a_monotonic_clock_going_backwards_does_not_go_back() {
    let mut restarted = snapshot(100, "b");
    restarted.mono = support::mono(0);
    restarted.at = support::utc(-3600);
    let mut later = snapshot(110, "b");
    later.mono = support::mono(10);
    later.at = support::utc(-3590);
    let spans = run(typing(0, 20, "a").chain([restarted.into(), later.into()]));
    assert_eq!(
        summary(&spans),
        [row(0, 20, Active, "a"), row(20, 30, Active, "b")]
    );
}

#[test]
fn a_long_silence_is_not_recorded() {
    let spans = run(typing(0, 20, "a").chain(typing(51, 71, "a")));
    assert_eq!(
        summary(&spans),
        [row(0, 20, Active, "a"), row(51, 71, Active, "a")]
    );
}

#[test]
fn a_forward_clock_jump_does_not_change_durations() {
    let mut jumped = snapshot(20, "a");
    jumped.at = support::utc(3620);
    let mut later = snapshot(30, "a");
    later.at = support::utc(3630);
    let spans = run(typing(0, 10, "a").chain([jumped.into(), later.into()]));
    assert_eq!(
        summary(&spans),
        [row(0, 10, Active, "a"), row(3620, 3630, Active, "a")]
    );
}

#[test]
fn a_clock_set_back_never_makes_spans_overlap() {
    let behind = |t: u64, title: &str| {
        let mut s = snapshot(t, title);
        s.at = support::utc(i64::try_from(t).expect("small") - 3600);
        Input::from(s)
    };
    let spans = run(typing(0, 20, "a").chain([
        behind(30, "a"),
        behind(40, "b"),
        Input::Gap {
            at: support::utc(50 - 3600),
            mono: support::mono(50),
            idle_for: std::time::Duration::ZERO,
        },
        behind(60, "c"),
        behind(70, "c"),
    ]));
    assert_eq!(
        summary(&spans),
        [
            row(0, 40, Active, "a"),
            row(40, 50, Active, "b"),
            // Not 50: the 10 s after the gap were withheld.
            row(60, 70, Active, "c"),
        ]
    );
}

#[test]
fn a_monotonic_clock_going_backwards_breaks_the_run() {
    let mut restarted = snapshot(100, "a");
    restarted.mono = support::mono(0);
    let mut later = snapshot(110, "a");
    later.mono = support::mono(10);
    let spans = run(typing(0, 20, "a").chain([restarted.into(), later.into()]));
    assert_eq!(
        summary(&spans),
        [row(0, 20, Active, "a"), row(100, 110, Active, "a")]
    );
}

#[test]
fn finish_leaves_nothing_behind() {
    let mut coalescer = Coalescer::default();
    assert_eq!(coalescer.finish(), []);
    assert_eq!(coalescer.push(gap(0)), []);
    assert_eq!(coalescer.push(snapshot(10, "a").into()), []);
    // A single snapshot has no duration.
    assert_eq!(coalescer.finish(), []);
    assert_eq!(coalescer.unreleased(), []);
}
