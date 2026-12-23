//! The acceptance criteria of issue #64: pause, resume and forget.

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use horarium_collector_api::{
    AppRef, Catalog, CoalescerConfig, Exclusions, Input, ReplayCollector, ReportedState, Signals,
    Snapshot,
};
use horarium_commands::{
    ForgetError, Moment, MonotonicInstant, Paused, Recorder, SILENT_AFTER, StoreError,
};
use horarium_model::{Timestamp, UtcInstant, Zone};
use proptest::prelude::*;
use rusqlite::Connection;
use tempfile::TempDir;

/// The system time of monotonic zero.
const ORIGIN: &str = "2027-03-01T08:00:00Z";

fn open(directory: &TempDir) -> Recorder {
    Recorder::open(
        directory.path().join("horarium.db"),
        CoalescerConfig::default(),
        Catalog::default(),
        Exclusions::built_in(),
    )
    .expect("open")
}

fn instant(second: u64) -> UtcInstant {
    ORIGIN.parse::<UtcInstant>().expect("time") + Duration::from_secs(second)
}

fn mono(second: u64) -> MonotonicInstant {
    MonotonicInstant::new(Duration::from_secs(second))
}

fn moment(wall: u64, second: u64) -> Moment {
    Moment {
        at: Timestamp::new(instant(wall), Zone::iana("UTC").expect("zone")),
        mono: mono(second),
        idle_for: Duration::ZERO,
    }
}

/// A snapshot whose system clock shows `wall` seconds after [`ORIGIN`].
fn snapshot(wall: u64, second: u64, title: &str) -> Input {
    let now = moment(wall, second);
    Snapshot {
        at: now.at,
        mono: now.mono,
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
    .into()
}

/// The moment at `second` with a system clock that is `behind` seconds late.
fn shifted_moment(second: u64, behind: u64) -> Moment {
    let mut now = moment(second, second);
    now.at = Timestamp::new(
        instant(second) - Duration::from_secs(behind),
        now.at.zone().clone(),
    );
    now
}

fn shifted(second: u64, behind: u64) -> Input {
    let now = shifted_moment(second, behind);
    match snapshot(second, second, "a") {
        Input::Snapshot(mut snapshot) => {
            snapshot.at = now.at;
            Input::Snapshot(snapshot)
        }
        gap @ Input::Gap { .. } => gap,
    }
}

/// Snapshots every 10 seconds of both clocks from `from` to `to`.
fn record(recorder: &mut Recorder, from: u64, to: u64, title: &str) {
    for second in (from..=to).step_by(10) {
        recorder
            .record(snapshot(second, second, title))
            .expect("record");
    }
}

/// The stored spans as seconds after [`ORIGIN`], read as another program would.
fn stored(directory: &TempDir) -> Vec<(i128, i128)> {
    let connection = Connection::open(directory.path().join("horarium.db")).expect("open");
    let origin = instant(0).as_nanosecond();
    let seconds = |ns: i64| (i128::from(ns) - origin) / 1_000_000_000;
    connection
        .prepare("SELECT start_ns, end_ns FROM raw_span ORDER BY start_ns")
        .expect("prepare")
        .query_map([], |row| Ok((seconds(row.get(0)?), seconds(row.get(1)?))))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

#[test]
fn a_pause_on_a_replayed_stream_leaves_no_span_and_status_shows_it() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/replay/paused.jsonl");
    let stream = ReplayCollector::open(fixture).expect("fixture");
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    for (index, input) in stream.inputs().iter().enumerate() {
        // Paused for 5 minutes at 08:00:45, between the third and fourth lines
        // of input, as in the replay test of `collector-api`.
        if index == 3 {
            recorder.pause(&moment(45, 45), mono(345)).expect("pause");
        }
        recorder.record(input.clone()).expect("record");
        if index == 4 {
            let status = recorder.status(&moment(90, 90).at).expect("status");
            assert!(!status.recording);
            assert_eq!(status.paused, Some(Paused::Until(instant(345))));
            assert_eq!(status.current, None);
            assert_eq!(status.today_total, Duration::from_secs(45));
        }
    }
    recorder.finish().expect("finish");
    assert_eq!(stored(&directory), [(0, 45), (350, 370)]);
}

#[test]
fn a_pause_withholds_its_time_and_resume_starts_a_new_span() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    record(&mut recorder, 0, 60, "a");

    recorder.pause(&moment(60, 60), mono(660)).expect("pause");
    record(&mut recorder, 70, 120, "a");
    let status = recorder.status(&moment(120, 120).at).expect("status");
    assert_eq!(status.paused, Some(Paused::Until(instant(660))));
    assert!(!status.recording);
    assert_eq!(status.current, None);
    assert_eq!(status.today_total, Duration::from_secs(60));

    recorder.resume(mono(130));
    // Read during the pause and still on its way.
    recorder.record(snapshot(125, 125, "a")).expect("record");
    record(&mut recorder, 140, 200, "a");
    let status = recorder.status(&moment(200, 200).at).expect("status");
    assert!(status.recording);
    assert_eq!(status.paused, None);
    assert_eq!(status.current.expect("open").since, instant(140));
    assert_eq!(stored(&directory), [(0, 60), (140, 200)]);
}

/// A pause is not a silent collector, however quiet it was before: the
/// recorder stops recording when it pauses, so `silent_for` stays `None`.
#[test]
fn a_pause_after_a_quiet_period_is_not_silence() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    recorder.record(snapshot(0, 0, "a")).expect("record");
    let quiet = SILENT_AFTER.as_secs() + 10;
    let status = recorder.status(&moment(quiet, quiet).at).expect("status");
    assert_eq!(status.silent_for, Some(Duration::from_secs(quiet)));

    recorder
        .pause_indefinitely(&moment(quiet, quiet))
        .expect("pause");
    let later = quiet + 60;
    let status = recorder.status(&moment(later, later).at).expect("status");
    assert_eq!(status.paused, Some(Paused::Indefinitely));
    assert!(!status.recording);
    assert_eq!(status.silent_for, None);
}

#[test]
fn a_pause_with_a_deadline_ends_by_itself() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    record(&mut recorder, 0, 60, "a");
    recorder.pause(&moment(60, 60), mono(120)).expect("pause");
    record(&mut recorder, 70, 180, "a");
    assert_eq!(
        recorder
            .status(&moment(180, 180).at)
            .expect("status")
            .paused,
        None
    );
    assert_eq!(stored(&directory), [(0, 60), (120, 180)]);
}

#[test]
fn forgetting_15_of_40_minutes_leaves_the_first_25() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    record(&mut recorder, 0, 20 * 60, "a");
    record(&mut recorder, 20 * 60 + 10, 40 * 60, "b");

    recorder
        .forget_last(&moment(40 * 60, 40 * 60), 15)
        .expect("forget");
    // The second span, `b`, was open and is cut too.
    assert_eq!(stored(&directory), [(0, 1210), (1210, 25 * 60)]);
    let status = recorder.status(&moment(2400, 2400).at).expect("status");
    assert_eq!(status.current, None);
    assert_eq!(status.today_total, Duration::from_mins(25));

    // Read before the command and still on its way.
    recorder.record(snapshot(2395, 2395, "b")).expect("record");
    record(&mut recorder, 2410, 2430, "b");
    assert_eq!(stored(&directory), [(0, 1210), (1210, 1500), (2410, 2430)]);
}

#[test]
fn forgetting_follows_recorded_time_after_the_clock_was_set_back() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    record(&mut recorder, 0, 3600, "a");
    // The system clock goes back an hour; the recording goes on from 3600.
    for second in (3610..=4200).step_by(10) {
        recorder
            .record(snapshot(second - 3600, second, "b"))
            .expect("record");
    }
    recorder
        .forget_last(&moment(600, 4200), 10)
        .expect("forget");
    assert_eq!(stored(&directory), [(0, 3600)]);
}

#[test]
fn a_clock_jump_during_a_pause_does_not_move_what_is_forgotten() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    record(&mut recorder, 0, 60, "a");
    recorder.pause_indefinitely(&moment(60, 60)).expect("pause");
    // Withheld while the system clock is an hour ahead, then set right again.
    recorder.record(snapshot(3670, 70, "a")).expect("record");
    recorder.resume(mono(90));
    record(&mut recorder, 100, 1200, "a");
    recorder
        .forget_last(&moment(1200, 1200), 15)
        .expect("forget");
    assert_eq!(stored(&directory), [(0, 60), (100, 300)]);
}

#[test]
fn forgetting_while_paused_keeps_the_pause() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    record(&mut recorder, 0, 120, "a");
    recorder
        .pause_indefinitely(&moment(120, 120))
        .expect("pause");
    recorder.forget_last(&moment(120, 120), 1).expect("forget");
    record(&mut recorder, 130, 180, "a");
    assert_eq!(stored(&directory), [(0, 60)]);
    let status = recorder.status(&moment(180, 180).at).expect("status");
    assert_eq!(status.paused, Some(Paused::Indefinitely));
}

#[test]
fn forgetting_takes_1_to_1440_minutes() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    record(&mut recorder, 0, 60, "a");
    for minutes in [0, 1441, u32::MAX] {
        let refused = recorder.forget_last(&moment(60, 60), minutes);
        assert!(
            matches!(refused, Err(ForgetError::Minutes(n)) if n == minutes),
            "{refused:?}"
        );
    }
    assert_eq!(stored(&directory), [(0, 60)]);
    recorder.forget_last(&moment(60, 60), 1440).expect("forget");
    assert_eq!(stored(&directory), []);
}

/// A connection in the middle of a read, as a second program would hold one.
fn reader(directory: &TempDir) -> Connection {
    let connection = Connection::open(directory.path().join("horarium.db")).expect("open");
    connection.execute_batch("BEGIN").expect("begin");
    connection
        .query_row("SELECT count(*) FROM raw_span", [], |row| {
            row.get::<_, i64>(0)
        })
        .expect("read");
    connection
}

#[test]
fn forgetting_tries_again_while_the_database_is_read() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    record(&mut recorder, 0, 120, "a");
    let reader = reader(&directory);
    // Longer than one attempt of the store waits.
    let held = Duration::from_secs(7);
    let started = Instant::now();
    let release = thread::spawn(move || {
        thread::sleep(held);
        drop(reader);
    });
    recorder.forget_last(&moment(120, 120), 1).expect("forget");
    assert!(started.elapsed() >= held);
    release.join().expect("reader");
    assert_eq!(stored(&directory), [(0, 60)]);
}

#[test]
fn forgetting_gives_up_on_a_reader_that_stays() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    record(&mut recorder, 0, 120, "a");
    let reader = reader(&directory);
    let started = Instant::now();
    let refused = recorder.forget_last(&moment(120, 120), 1);
    let waited = started.elapsed();
    assert!(
        matches!(refused, Err(ForgetError::Store(StoreError::Busy))),
        "{refused:?}"
    );
    assert!(waited > Duration::from_secs(20), "{waited:?}");
    assert!(waited < Duration::from_secs(45), "{waited:?}");

    drop(reader);
    recorder.forget_last(&moment(120, 120), 1).expect("again");
    assert_eq!(stored(&directory), [(0, 60)]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// The system clock is set back any number of times while recording, then
    /// there is a pause and the command is repeated: it deletes the last
    /// minutes of recorded time and nothing before them, and what is recorded
    /// after the pause is put after it.
    #[test]
    fn forgetting_deletes_the_last_minutes_and_nothing_more(
        set_back in prop::collection::vec(prop_oneof![9 => Just(0_u64), 1 => 1_u64..4000], 1..60),
        paused in 0_u64..600,
        minutes in 1_u32..15,
        repeats in 1_usize..4,
    ) {
        let directory = TempDir::new().expect("directory");
        let mut recorder = open(&directory);
        recorder.record(snapshot(0, 0, "a")).expect("record");
        let (mut second, mut behind) = (0, 0);
        for step in set_back {
            second += 10;
            behind += step;
            // The clock may be set back to before ORIGIN.
            recorder.record(shifted(second, behind)).expect("record");
        }
        let recorded = second;
        let now = recorded + paused;
        recorder
            .pause_indefinitely(&shifted_moment(recorded, behind))
            .expect("pause");
        for _ in 0..repeats {
            recorder
                .forget_last(&shifted_moment(now, behind), minutes)
                .expect("forget");
        }

        let start = now.saturating_sub(u64::from(minutes) * 60);
        let kept = recorded.min(start);
        let mut expected = Vec::new();
        if kept > 0 {
            expected.push((0, i128::from(kept)));
        }
        prop_assert_eq!(&stored(&directory), &expected);

        recorder.resume(mono(now));
        for second in [now + 10, now + 20] {
            recorder.record(shifted(second, behind)).expect("record");
        }
        recorder.finish().expect("finish");
        // With a clock set back the new run starts where the timeline is.
        let from = if behind == 0 { now + 10 } else { (now + 10).max(recorded) };
        expected.push((i128::from(from), i128::from(from + 10)));
        prop_assert_eq!(stored(&directory), expected);
    }
}
