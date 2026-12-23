//! The acceptance criteria of issue #61, on a replay fixture and on synthetic
//! streams.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

use horarium_collector_api::{
    AppRef, Catalog, Coalescer, CoalescerConfig, Exclusions, Input, MonotonicInstant,
    PresenceState, PrivacyFilter, RawSpan, ReplayCollector, ReportedState, Signals, Snapshot,
};
use horarium_commands::{
    Access, Recorder, RecordingState, SILENT_AFTER, STATUS_FILE_VERSION, State, StatusFile, Today,
    inspect, recording_line,
};
use horarium_model::{Date, Timestamp, UtcInstant, Zone};
use proptest::prelude::*;
use tempfile::TempDir;

fn open(directory: &TempDir) -> Recorder {
    Recorder::open(
        directory.path().join("horarium.db"),
        CoalescerConfig::default(),
        Catalog::default(),
        Exclusions::built_in(),
    )
    .expect("open")
}

fn timestamp(at: &str, zone: &str) -> Timestamp {
    Timestamp::new(at.parse().expect("time"), Zone::iana(zone).expect("zone"))
}

fn snapshot(at: Timestamp, mono: u64, title: &str) -> Snapshot {
    Snapshot {
        at,
        mono: MonotonicInstant::new(Duration::from_secs(mono)),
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

/// Snapshots every 10 seconds from `start` for `seconds`, the last one closing
/// the stretch.
fn record(recorder: &mut Recorder, start: &str, zone: &str, mono: u64, seconds: u64, title: &str) {
    let start: UtcInstant = start.parse().expect("time");
    let zone = Zone::iana(zone).expect("zone");
    for second in (0..=seconds).step_by(10) {
        let at = Timestamp::new(start + Duration::from_secs(second), zone.clone());
        recorder
            .record(snapshot(at, mono + second, title).into())
            .expect("record");
    }
}

fn rows(today: &Today) -> Vec<(&str, u64)> {
    today
        .rows
        .iter()
        .map(|row| {
            let title = row.window_title.as_deref().unwrap_or_default();
            (title, row.duration.as_secs())
        })
        .collect()
}

#[test]
fn a_replayed_day_gives_the_expected_today_and_keeps_nothing_withheld() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let stream = ReplayCollector::open(root.join("../../fixtures/replay/excluded-app.jsonl"))
        .expect("fixture");
    let withheld = [
        "1Password",
        "1password",
        "Synthetic vault",
        "session",
        "Private tab",
    ];
    // The fixture holds each of these, so their absence below means something.
    let raw = format!("{:?}", stream.inputs());
    assert!(withheld.iter().all(|text| raw.contains(text)));

    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    for input in stream.inputs() {
        recorder.record(input.clone()).expect("record");
    }
    let now = timestamp("2027-03-01T08:02:30Z", "Europe/Madrid");
    let today = recorder.today(&now).expect("today");
    let json = serde_json::to_string_pretty(&today).expect("serializable") + "\n";

    let expected = root.join("tests/expected/excluded-app.today.json");
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        fs::write(&expected, &json).expect("write");
    }
    assert_eq!(json, fs::read_to_string(expected).expect("expected file"));

    recorder.finish().expect("finish");
    drop(recorder);
    for entry in fs::read_dir(directory.path()).expect("list") {
        let bytes = fs::read(entry.expect("entry").path()).expect("read");
        let stored = String::from_utf8_lossy(&bytes);
        for text in withheld {
            assert!(!stored.contains(text), "{text} reached the disk");
        }
    }
}

#[test]
fn time_across_midnight_goes_to_both_local_days() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    // Madrid is an hour ahead of UTC: 23:59:00 to 00:02:00 local.
    record(
        &mut recorder,
        "2027-03-01T22:59:00Z",
        "Europe/Madrid",
        0,
        180,
        "a",
    );

    let before = timestamp("2027-03-01T22:59:30Z", "Europe/Madrid");
    let after = timestamp("2027-03-01T23:01:00Z", "Europe/Madrid");
    assert_eq!(rows(&recorder.today(&before).expect("today")), [("a", 60)]);
    assert_eq!(rows(&recorder.today(&after).expect("today")), [("a", 120)]);
}

#[test]
fn travel_does_not_move_recorded_time_to_another_day() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    // 23:30 on 1 March in Madrid, already 2 March in Tokyo.
    record(
        &mut recorder,
        "2027-03-01T22:30:00Z",
        "Europe/Madrid",
        0,
        60,
        "madrid",
    );
    recorder.finish().expect("finish");
    // 08:00 on 2 March in Tokyo, still 1 March in Madrid.
    record(
        &mut recorder,
        "2027-03-01T23:00:00Z",
        "Asia/Tokyo",
        1800,
        120,
        "tokyo",
    );

    for (zone, at, expected) in [
        ("Asia/Tokyo", "2027-03-02T01:00:00Z", ("tokyo", 120)),
        ("Asia/Tokyo", "2027-03-01T01:00:00Z", ("madrid", 60)),
        ("Europe/Madrid", "2027-03-01T22:00:00Z", ("madrid", 60)),
        ("Europe/Madrid", "2027-03-02T12:00:00Z", ("tokyo", 120)),
    ] {
        let today = recorder.today(&timestamp(at, zone)).expect("today");
        assert_eq!(rows(&today), [expected], "{at} {zone}");
    }
}

#[test]
fn status_shows_the_open_span() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    let now = timestamp("2027-03-01T09:00:00Z", "Europe/Madrid");
    let status = recorder.status(&now).expect("status");
    assert!(!status.recording);
    assert_eq!(status.current, None);

    record(
        &mut recorder,
        "2027-03-01T08:00:00Z",
        "Europe/Madrid",
        0,
        60,
        "a",
    );
    let status = recorder.status(&now).expect("status");
    let current = status.current.expect("open");
    assert!(status.recording);
    assert_eq!(current.state, State::Active);
    assert_eq!(current.app.expect("app").name, "Example Editor");
    assert_eq!(current.window_title.as_deref(), Some("a"));
    assert_eq!(current.since.to_string(), "2027-03-01T08:00:00Z");
    assert_eq!(current.since_offset_seconds, 3600);
    assert_eq!(status.today_total, Duration::from_secs(60));

    // A window that has just changed has no length yet and is still current.
    let at = timestamp("2027-03-01T08:01:05Z", "Europe/Madrid");
    recorder
        .record(snapshot(at, 65, "b").into())
        .expect("record");
    let status = recorder.status(&now).expect("status");
    let current = status.current.expect("open");
    assert_eq!(current.window_title.as_deref(), Some("b"));
    assert_eq!(current.since.to_string(), "2027-03-01T08:01:05Z");
    assert_eq!(status.today_total, Duration::from_secs(65));

    // An excluded application is not shown.
    let at = timestamp("2027-03-01T08:01:10Z", "Europe/Madrid");
    let mut excluded = snapshot(at, 70, "vault");
    excluded.app.bundle_id = "com.bitwarden.desktop".to_owned();
    recorder.record(excluded.into()).expect("record");
    let status = recorder.status(&now).expect("status");
    assert!(status.recording);
    assert_eq!(status.current, None);

    recorder.finish().expect("finish");
    let status = recorder.status(&now).expect("status");
    assert!(!status.recording);
    assert_eq!(status.current, None);
    assert_eq!(status.today_total, Duration::from_secs(70));
}

#[test]
fn an_input_out_of_range_does_not_start_recording() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = open(&directory);
    let at = timestamp("2300-01-01T00:00:00Z", "UTC");
    let refused = recorder.record(snapshot(at.clone(), 0, "a").into());
    assert!(
        matches!(refused, Err(horarium_store::StoreError::TimeOutOfRange)),
        "{refused:?}"
    );
    let status = recorder.status(&at).expect("status");
    assert!(!status.recording);
    assert_eq!(status.silent_for, None);
    assert_eq!(status.current, None);
}

/// `08:00:00Z` plus `seconds`, in Madrid.
fn at_seconds(seconds: u64) -> Timestamp {
    let start: UtcInstant = "2027-03-01T08:00:00Z".parse().expect("time");
    Timestamp::new(
        start + Duration::from_secs(seconds),
        Zone::iana("Europe/Madrid").expect("zone"),
    )
}

fn fresh_status(at: &Timestamp) -> StatusFile {
    StatusFile {
        version: STATUS_FILE_VERSION,
        written_at: at.instant(),
        pid: 1,
        app_version: "0.0.0".to_owned(),
        state: RecordingState::Recording,
        accessibility: Access::Unknown,
        ax_field: Vec::new(),
        settings_problems: Vec::new(),
        automation: vec![],
        records_private: vec![],
    }
}

#[test]
fn a_collector_that_stops_sending_is_reported_silent() {
    // The collector's contract is a report at least every 5 seconds. One
    // second of margin keeps a sample that lands on the limit from counting
    // as silence.
    assert_eq!(
        SILENT_AFTER,
        Duration::from_secs(5) + Duration::from_secs(1)
    );

    let directory = TempDir::new().expect("directory");
    let path = directory.path().join("horarium.db");
    let mut recorder = Recorder::open(
        &path,
        CoalescerConfig::default(),
        Catalog::default(),
        Exclusions::built_in(),
    )
    .expect("open");

    let before = recorder.status(&at_seconds(0)).expect("status");
    assert!(!before.recording);
    assert_eq!(before.silent_for, None);

    // Two snapshots, so the open span has a length a reader can see.
    recorder
        .record(snapshot(at_seconds(0), 0, "a").into())
        .expect("record");
    recorder
        .record(snapshot(at_seconds(5), 5, "a").into())
        .expect("record");

    let on_time = at_seconds(5 + SILENT_AFTER.as_secs());
    let status = recorder.status(&on_time).expect("status");
    assert!(status.recording);
    assert_eq!(status.silent_for, None);
    assert_eq!(recording_line(status.silent_for), "recording");

    let late = at_seconds(5 + SILENT_AFTER.as_secs() + 1);
    let status = recorder.status(&late).expect("status");
    let silent = Duration::from_secs(SILENT_AFTER.as_secs() + 1);
    assert!(status.recording);
    assert_eq!(status.silent_for, Some(silent));
    assert_eq!(
        recording_line(status.silent_for),
        "recording, but no input for 7 s"
    );

    let read = inspect(&path, &late)
        .expect("inspect")
        .status(&late, &Ok(Some(fresh_status(&late))));
    assert_eq!(read.silent_for, Some(silent));
    assert_eq!(
        recording_line(read.silent_for),
        recording_line(status.silent_for)
    );

    // A pause is not a silent collector: nothing is being recorded.
    let mut paused = fresh_status(&late);
    paused.state = RecordingState::Paused;
    let read = inspect(&path, &late)
        .expect("inspect")
        .status(&late, &Ok(Some(paused)));
    assert!(!read.recording);
    assert_eq!(read.silent_for, None);

    // A heartbeat clears it. A clock behind that heartbeat is not silence.
    let beat = at_seconds(20);
    recorder
        .record(snapshot(beat.clone(), 20, "a").into())
        .expect("record");
    assert_eq!(recorder.status(&beat).expect("status").silent_for, None);
    let behind = at_seconds(19);
    assert_eq!(recorder.status(&behind).expect("status").silent_for, None);

    // Nothing in front is one gap and then quiet. That is not a hung collector.
    recorder
        .record(Input::Gap {
            at: at_seconds(25),
            mono: MonotonicInstant::new(Duration::from_secs(25)),
            idle_for: Duration::ZERO,
        })
        .expect("record");
    let much_later = at_seconds(25 + SILENT_AFTER.as_secs() + 30);
    let status = recorder.status(&much_later).expect("status");
    assert!(status.recording);
    assert_eq!(status.silent_for, None);
    let read = inspect(&path, &much_later)
        .expect("inspect")
        .status(&much_later, &Ok(Some(fresh_status(&much_later))));
    assert_eq!(read.silent_for, None);

    // A withheld snapshot is still a heartbeat: the filter stores a gap, and
    // the collector was sampling.
    let mut excluded = snapshot(at_seconds(80), 80, "vault");
    excluded.app.bundle_id = "com.bitwarden.desktop".to_owned();
    recorder.record(excluded.into()).expect("record");
    let still = at_seconds(80 + SILENT_AFTER.as_secs());
    assert_eq!(recorder.status(&still).expect("status").silent_for, None);
    let hung = at_seconds(80 + SILENT_AFTER.as_secs() + 4);
    assert_eq!(
        recorder.status(&hung).expect("status").silent_for,
        Some(Duration::from_secs(SILENT_AFTER.as_secs() + 4))
    );

    recorder.finish().expect("finish");
    let status = recorder.status(&hung).expect("status");
    assert!(!status.recording);
    assert_eq!(status.silent_for, None);
}

#[test]
fn locked_or_asleep_is_not_a_silent_collector() {
    // The collector reports at least every 5 seconds only while the session is
    // active, idle included. Silence during a lock or sleep is expected.
    for state in [ReportedState::Locked, ReportedState::Asleep] {
        let directory = TempDir::new().expect("directory");
        let path = directory.path().join("horarium.db");
        let mut recorder = Recorder::open(
            &path,
            CoalescerConfig::default(),
            Catalog::default(),
            Exclusions::built_in(),
        )
        .expect("open");
        recorder
            .record(snapshot(at_seconds(0), 0, "a").into())
            .expect("record");
        recorder
            .record(snapshot(at_seconds(5), 5, "a").into())
            .expect("record");
        let mut away = snapshot(at_seconds(10), 10, "a");
        away.state = state;
        recorder.record(away.clone().into()).expect("record");
        // A second sample gives the away span a length a reader can see.
        away.at = at_seconds(15);
        away.mono = MonotonicInstant::new(Duration::from_secs(15));
        recorder.record(away.into()).expect("record");

        let later = at_seconds(15 + SILENT_AFTER.as_secs() + 30);
        let status = recorder.status(&later).expect("status");
        assert!(status.recording, "{state:?}");
        assert_eq!(status.silent_for, None, "{state:?}");
        let read = inspect(&path, &later)
            .expect("inspect")
            .status(&later, &Ok(Some(fresh_status(&later))));
        assert_eq!(read.silent_for, None, "{state:?}");
    }
}

#[test]
fn a_users_exclusions_add_to_the_built_in_list() {
    let directory = TempDir::new().expect("directory");
    let mut recorder = Recorder::open(
        directory.path().join("horarium.db"),
        CoalescerConfig::default(),
        Catalog::default(),
        Exclusions::parse("user.yaml", "bundle_ids: [com.example.editor]\n").expect("list"),
    )
    .expect("open");
    record(
        &mut recorder,
        "2027-03-01T08:00:00Z",
        "Europe/Madrid",
        0,
        60,
        "a",
    );
    let now = timestamp("2027-03-01T09:00:00Z", "Europe/Madrid");
    assert_eq!(recorder.today(&now).expect("today").rows, []);
}

#[test]
fn a_users_exclusion_file_is_loaded_and_applied() {
    // `snapshot` always records the app `com.example.editor`, and only a
    // user's file can exclude it: the built-in list does not.
    assert!(!Exclusions::built_in().excludes_app("com.example.editor"));
    // The control file names another app, so the same recording keeps a row.
    // The same recording under a file that names the recorded app keeps none.
    for (listed, expected_rows) in [("com.example.other", 1), ("com.example.editor", 0)] {
        let directory = TempDir::new().expect("directory");
        let database = directory.path().join("horarium.db");
        let file = horarium_commands::exclusions_file_path(&database);
        std::fs::write(&file, format!("bundle_ids: [{listed}]\n")).expect("write");
        #[cfg(unix)]
        std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .expect("mode");
        let mut recorder = Recorder::open(
            &database,
            CoalescerConfig::default(),
            Catalog::default(),
            horarium_commands::load_exclusions(&file).expect("list"),
        )
        .expect("open");
        record(
            &mut recorder,
            "2027-03-01T08:00:00Z",
            "Europe/Madrid",
            0,
            60,
            "a",
        );
        let now = timestamp("2027-03-01T09:00:00Z", "Europe/Madrid");
        let today = recorder.today(&now).expect("today");
        assert_eq!(today.rows.len(), expected_rows, "file lists {listed}");
    }
}

/// One step of a random stream.
#[derive(Clone, Debug)]
struct Step {
    seconds: u64,
    gap: bool,
    zone: usize,
    app: usize,
    title: usize,
    idle: u64,
    state: ReportedState,
}

const ZONES: [&str; 3] = ["Europe/Madrid", "Asia/Tokyo", "America/New_York"];
const APPS: [&str; 3] = [
    "com.example.editor",
    "com.example.browser",
    "com.bitwarden.desktop",
];

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let step = (
        // Mostly regular reports, sometimes a silence.
        prop_oneof![8 => 1_u64..=30, 1 => 31_u64..=600],
        prop::bool::weighted(0.05),
        prop_oneof![12 => Just(0_usize), 1 => 1_usize..3],
        0_usize..3,
        0_usize..3,
        prop_oneof![8 => Just(0_u64), 1 => 1_u64..=400],
        prop_oneof![
            10 => Just(ReportedState::Active),
            1 => Just(ReportedState::Locked),
            1 => Just(ReportedState::Asleep),
        ],
    )
        .prop_map(|(seconds, gap, zone, app, title, idle, state)| Step {
            seconds,
            gap,
            zone,
            app,
            title,
            idle,
            state,
        });
    prop::collection::vec(step, 1..60)
}

fn inputs(start: u64, steps: &[Step]) -> Vec<Input> {
    // A few minutes before midnight in one of the zones.
    let origin: UtcInstant = ["2027-03-01T22:55:00Z", "2027-03-01T14:55:00Z"]
        [usize::try_from(start % 2).expect("small")]
    .parse()
    .expect("time");
    let mut second = 0;
    steps
        .iter()
        .map(|step| {
            second += step.seconds;
            let zone = Zone::iana(ZONES[step.zone]).expect("zone");
            let at = Timestamp::new(origin + Duration::from_secs(second), zone);
            let mono = MonotonicInstant::new(Duration::from_secs(second));
            let idle_for = Duration::from_secs(step.idle);
            if step.gap {
                return Input::Gap { at, mono, idle_for };
            }
            let mut snapshot = snapshot(at, second, &format!("title {}", step.title));
            APPS[step.app].clone_into(&mut snapshot.app.bundle_id);
            snapshot.idle_for = idle_for;
            snapshot.state = step.state;
            snapshot.into()
        })
        .collect()
}

/// The active seconds per local date, counted one second at a time, so that it
/// shares no splitting logic with the command.
fn active_seconds(spans: &[RawSpan]) -> BTreeMap<Date, u64> {
    let mut days = BTreeMap::new();
    for raw in spans.iter().filter(|s| s.state == PresenceState::Active) {
        let mut at = raw.span.start().instant();
        while at < raw.span.end() {
            *days.entry(raw.span.zone().local_date(at)).or_insert(0) += 1;
            at += Duration::from_secs(1);
        }
    }
    days
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn todays_total_is_the_sum_of_the_days_active_raw_spans(
        start in 0_u64..2,
        steps in steps(),
    ) {
        let inputs = inputs(start, &steps);
        let filter = PrivacyFilter::new(Catalog::default(), Exclusions::built_in());
        let mut coalescer = Coalescer::default();
        let mut spans: Vec<RawSpan> = inputs
            .iter()
            .flat_map(|input| coalescer.push(filter.apply(input.clone())))
            .collect();
        // Still unfinished: the unreleased tail counts too.
        spans.extend(coalescer.unreleased());
        let expected = active_seconds(&spans);

        let directory = TempDir::new().expect("directory");
        let mut recorder = open(&directory);
        for input in inputs {
            recorder.record(input).expect("record");
        }
        for date in ["2027-02-28", "2027-03-01", "2027-03-02", "2027-03-03"] {
            let date: Date = date.parse().expect("date");
            let now = timestamp(&format!("{date}T12:00:00Z"), "UTC");
            let today = recorder.today(&now).expect("today");
            let seconds = expected.get(&date).copied().unwrap_or(0);
            prop_assert_eq!(today.total, Duration::from_secs(seconds), "{}", date);
            prop_assert_eq!(today.total, today.rows.iter().map(|r| r.duration).sum());
        }
    }
}
