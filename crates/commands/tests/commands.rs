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
use horarium_commands::{Recorder, State, Today};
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
    assert_eq!(status.current, None);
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
