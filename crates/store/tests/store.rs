//! The acceptance criteria of the store, on the replay fixtures and on
//! synthetic streams.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use horarium_collector_api::{
    AppRef, Coalescer, CoalescerConfig, Input, MonotonicInstant, RawSpan, ReplayCollector,
    ReportedState, Signals, Snapshot, Url,
};
use horarium_model::{Interval, Timestamp, UtcInstant, Zone};
use horarium_store::{Store, StoreError};
use proptest::prelude::*;

const FIXTURES: [&str; 3] = ["office-day", "travel-day", "interrupted-day"];

fn fixture(name: &str) -> Vec<Input> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/replay")
        .join(format!("{name}.jsonl"));
    ReplayCollector::open(path)
        .expect("fixture")
        .inputs()
        .to_vec()
}

fn open(path: &Path) -> Store {
    Store::open(path, CoalescerConfig::default()).expect("open")
}

/// Everything stored, released or not, in time order.
fn all(store: &Store) -> Vec<RawSpan> {
    let mut spans = store.released_spans().expect("released");
    spans.extend(store.unreleased_spans().expect("unreleased"));
    spans
}

fn at(seconds: i64) -> UtcInstant {
    let start = "2027-03-01T00:00:00Z".parse::<UtcInstant>().expect("time");
    let offset = Duration::from_secs(seconds.unsigned_abs());
    if seconds < 0 {
        start.checked_sub(offset)
    } else {
        start.checked_add(offset)
    }
    .expect("in range")
}

fn snapshot(second: i64, title: &str) -> Snapshot {
    Snapshot {
        at: Timestamp::new(at(second), Zone::iana("Europe/Madrid").expect("zone")),
        mono: MonotonicInstant::new(Duration::from_secs(second.unsigned_abs())),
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

/// Records `title` from second `from` to second `to`, one input per 5 seconds.
fn record(store: &mut Store, from: i64, to: i64, title: &str) {
    let mut second = from;
    while second <= to {
        store
            .record(snapshot(second, title).into())
            .expect("record");
        second += 5;
    }
}

fn intervals(spans: &[RawSpan]) -> Vec<Interval> {
    spans.iter().map(|raw| raw.span.interval()).collect()
}

fn range(from: i64, to: i64) -> Interval {
    Interval::new(at(from), at(to)).expect("ordered")
}

#[test]
fn spans_from_the_fixtures_read_back_equal() {
    for name in FIXTURES {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("db");
        let mut coalescer = Coalescer::default();
        let mut expected = Vec::new();
        let mut store = open(&path);
        for input in fixture(name) {
            expected.extend(coalescer.push(input.clone()));
            store.record(input).expect("record");
        }
        expected.extend(coalescer.finish());
        store.finish().expect("finish");
        assert!(!expected.is_empty(), "{name}");
        assert_eq!(store.released_spans().expect("read"), expected, "{name}");

        drop(store);
        let reopened = open(&path);
        assert_eq!(all(&reopened), expected, "{name}");
    }
}

#[test]
fn every_field_reads_back_equal() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    let mut full = snapshot(0, "");
    full.at = Timestamp::new(
        at(0).checked_add(Duration::from_nanos(1)).expect("time"),
        Zone::fixed(0).expect("zone"),
    );
    full.url = Some(Url::parse("https://example.com/a%20b").expect("url"));
    full.method_field = Some("a project".to_owned());
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt as _;
        let bytes = b"/tmp/not-\xff-utf8".to_vec();
        full.document = Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)));
    }
    full.signals = Signals {
        call: true,
        fullscreen_video: false,
    };
    let mut named_utc = snapshot(5, "x");
    named_utc.at = Timestamp::new(at(5), Zone::iana("UTC").expect("zone"));
    named_utc.window_title = None;

    let mut coalescer = Coalescer::default();
    let mut expected = Vec::new();
    let mut store = open(&path);
    for input in [full, named_utc, snapshot(10, "end")] {
        expected.extend(coalescer.push(input.clone().into()));
        store.record(input.into()).expect("record");
    }
    expected.extend(coalescer.finish());
    store.finish().expect("finish");
    assert_eq!(expected.len(), 2);
    assert_eq!(store.released_spans().expect("read"), expected);
}

/// Copies the database and its log as they are on disk while the writer still
/// has them open, which is what a killed process leaves behind.
fn kill(path: &Path, into: &Path) -> PathBuf {
    let copy = into.join("db");
    fs::copy(path, &copy).expect("database");
    let wal = |p: &Path| PathBuf::from(format!("{}-wal", p.display()));
    fs::copy(wal(path), wal(&copy)).expect("log");
    copy
}

#[test]
fn a_kill_after_any_input_loses_nothing_that_was_recorded() {
    for name in FIXTURES {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("db");
        let mut store = open(&path);
        let mut coalescer = Coalescer::default();
        let mut released = Vec::new();
        for input in fixture(name) {
            released.extend(coalescer.push(input.clone()));
            store.record(input).expect("record");

            let after = tempfile::tempdir().expect("temporary directory");
            let survivor = open(&kill(&path, after.path()));
            // Every closed span, and the whole tail up to the last input.
            let mut expected = released.clone();
            expected.extend(coalescer.unreleased());
            assert_eq!(all(&survivor), expected, "{name}");
        }
    }
}

#[test]
fn recording_after_a_kill_keeps_the_checkpointed_tail() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    let mut store = open(&path);
    record(&mut store, 0, 60, "before");
    assert_eq!(store.released_spans().expect("read").len(), 0);

    let after = tempfile::tempdir().expect("temporary directory");
    let copy = kill(&path, after.path());
    let mut survivor = open(&copy);
    assert_eq!(
        intervals(&survivor.released_spans().expect("read")),
        [range(0, 60)]
    );
    record(&mut survivor, 100, 110, "after");
    survivor.finish().expect("finish");
    assert_eq!(intervals(&all(&survivor)), [range(0, 60), range(100, 110)]);
}

#[test]
fn a_clock_set_back_across_a_restart_does_not_overlap() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    let mut store = open(&path);
    record(&mut store, 100, 120, "first");
    store.finish().expect("finish");
    drop(store);

    let mut store = open(&path);
    record(&mut store, 0, 20, "second");
    store.finish().expect("finish");
    assert_eq!(intervals(&all(&store)), [range(100, 120), range(120, 140)]);
}

/// A store that starts a new timeline when the floor is more than a minute
/// ahead of the clock.
fn open_with_limit(path: &Path) -> Store {
    let config = CoalescerConfig {
        max_lead: Duration::from_mins(1),
        ..CoalescerConfig::default()
    };
    Store::open(path, config).expect("open")
}

/// Everything stored, released or not, in time order.
fn sorted(store: &Store) -> Vec<RawSpan> {
    let mut spans = all(store);
    spans.sort_by_key(|raw| raw.span.start().instant());
    spans
}

fn title(raw: &RawSpan) -> &str {
    raw.content
        .as_ref()
        .and_then(|content| content.window_title.as_deref())
        .expect("a title")
}

#[test]
fn a_clock_far_ahead_across_a_restart_starts_a_new_timeline() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    let mut store = open_with_limit(&path);
    record(&mut store, 1_000, 1_020, "wrong clock");
    store.finish().expect("finish");
    drop(store);

    let mut store = open_with_limit(&path);
    record(&mut store, 0, 20, "right clock");
    store.finish().expect("finish");
    let spans = sorted(&store);
    assert_eq!(intervals(&spans), [range(0, 20), range(1_000, 1_020)]);
    assert_eq!(spans[0].timeline.number(), 1);
    assert_eq!(spans[1].timeline.number(), 0);

    // The next restart resumes the newest timeline, not the latest end.
    drop(store);
    let mut store = open_with_limit(&path);
    record(&mut store, 30, 40, "right clock");
    store.finish().expect("finish");
    assert_eq!(
        intervals(&sorted(&store)),
        [range(0, 20), range(30, 40), range(1_000, 1_020)]
    );
}

#[test]
fn a_clock_within_the_limit_stays_on_the_timeline() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    let mut store = open_with_limit(&path);
    record(&mut store, 30, 50, "a");
    store.finish().expect("finish");
    drop(store);
    let mut store = open_with_limit(&path);
    record(&mut store, 0, 20, "b");
    store.finish().expect("finish");
    assert_eq!(intervals(&all(&store)), [range(30, 50), range(50, 70)]);
    assert!(all(&store).iter().all(|raw| raw.timeline.number() == 0));
}

#[test]
fn the_later_timeline_wins_where_two_cover_the_same_time() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    let mut store = open_with_limit(&path);
    record(&mut store, 1_000, 1_040, "wrong clock");
    store.finish().expect("finish");
    drop(store);

    let mut store = open_with_limit(&path);
    record(&mut store, 0, 5, "right clock");
    record(&mut store, 1_010, 1_020, "caught up");
    store.finish().expect("finish");

    // The old span is cut around the new one, and says the same on both sides.
    let spans = sorted(&store);
    assert_eq!(
        intervals(&spans),
        [
            range(0, 5),
            range(1_000, 1_010),
            range(1_010, 1_020),
            range(1_020, 1_040)
        ]
    );
    let titles: Vec<&str> = spans.iter().map(title).collect();
    assert_eq!(
        titles,
        ["right clock", "wrong clock", "caught up", "wrong clock"]
    );
    assert_eq!(spans[1].timeline, spans[3].timeline);

    // Reads of a range and the reader of another process agree.
    let around = range(1_005, 1_015);
    let found = store.spans_overlapping(around).expect("read");
    assert_eq!(
        intervals(&found),
        [range(1_000, 1_010), range(1_010, 1_020)]
    );
    let reading = horarium_store::read(&path, around).expect("read");
    assert_eq!(intervals(&reading.spans), intervals(&found));
    let released = store.released_spans().expect("released");
    let unreleased = store.unreleased_spans().expect("unreleased");
    assert_eq!(released.len() + unreleased.len(), spans.len());
}

#[test]
fn the_tail_follows_the_newest_timeline() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    let mut store = open_with_limit(&path);
    record(&mut store, 1_000, 1_020, "wrong clock");
    store.finish().expect("finish");
    drop(store);
    let mut store = open_with_limit(&path);
    record(&mut store, 0, 20, "right clock");
    store.finish().expect("finish");
    drop(store);
    // Unreleased rows in both timelines, the lower one with the later start.
    let connection = rusqlite::Connection::open(&path).expect("open");
    connection
        .execute("UPDATE raw_span SET released = 0", [])
        .expect("update");

    let reading = horarium_store::read(&path, range(0, 2_000)).expect("read");
    let tail = reading.tail.expect("a tail");
    assert_eq!(tail.span.end(), at(20));
    assert_eq!(Some(tail.span.end()), reading.newest_end);
}

#[test]
fn the_newest_end_follows_the_newest_timeline() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    let mut store = open_with_limit(&path);
    record(&mut store, 1_000, 1_020, "wrong clock");
    store.finish().expect("finish");
    drop(store);
    let mut store = open_with_limit(&path);
    record(&mut store, 0, 20, "right clock");
    store.finish().expect("finish");
    let reading = horarium_store::read(&path, range(0, 2_000)).expect("read");
    assert_eq!(reading.newest_end, Some(at(20)));
}

#[test]
fn a_deletion_cuts_every_timeline_and_keeps_each_piece_in_its_own() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    let mut store = open_with_limit(&path);
    record(&mut store, 1_000, 1_040, "wrong clock");
    store.finish().expect("finish");
    drop(store);
    let mut store = open_with_limit(&path);
    record(&mut store, 0, 5, "right clock");
    store.finish().expect("finish");

    store.delete_range(range(1_010, 1_020)).expect("delete");
    store.delete_range(range(1, 3)).expect("delete");
    let spans = sorted(&store);
    assert_eq!(
        intervals(&spans),
        [
            range(0, 1),
            range(3, 5),
            range(1_000, 1_010),
            range(1_020, 1_040)
        ]
    );
    // Both cut rows were split, each into pieces of its own timeline.
    assert_eq!(spans[0].timeline, spans[1].timeline);
    assert_eq!(spans[2].timeline, spans[3].timeline);
    assert_ne!(spans[0].timeline, spans[2].timeline);
}

#[test]
fn deleting_records_from_a_clock_in_the_future_releases_the_pin() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let mut store = open(&directory.path().join("db"));
    record(&mut store, 10_000, 10_010, "wrong clock");
    store.finish().expect("finish");
    store.delete_range(range(9_000, 20_000)).expect("delete");
    record(&mut store, 0, 10, "right clock");
    store.finish().expect("finish");
    assert_eq!(intervals(&all(&store)), [range(0, 10)]);
}

#[test]
fn a_deletion_finishes_the_running_tail_first() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let mut store = open(&directory.path().join("db"));
    record(&mut store, 0, 100, "running");
    assert_ne!(store.unreleased_spans().expect("read").len(), 0);

    store.delete_range(range(40, 60)).expect("delete");
    record(&mut store, 105, 115, "running");
    store.finish().expect("finish");
    assert_eq!(
        intervals(&all(&store)),
        [range(0, 40), range(60, 100), range(105, 115)]
    );
}

#[test]
fn a_deletion_in_the_middle_of_a_span_keeps_what_a_method_read_on_both_sides() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let mut store = open(&directory.path().join("db"));
    for second in (0..=100).step_by(5) {
        let mut input = snapshot(second, "session");
        input.method_field = Some("a project".to_owned());
        store.record(input.into()).expect("record");
    }
    store.finish().expect("finish");
    store.delete_range(range(40, 60)).expect("delete");
    let spans = all(&store);
    assert_eq!(intervals(&spans), [range(0, 40), range(60, 100)]);
    for span in spans {
        let content = span.content.expect("content");
        assert_eq!(content.method_field.as_deref(), Some("a project"));
    }
}

#[test]
fn deleting_everything_with_an_unbounded_range_works() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let mut store = open(&directory.path().join("db"));
    record(&mut store, 0, 60, "a");
    store
        .delete_range(Interval::new(UtcInstant::MIN, UtcInstant::MAX).expect("ordered"))
        .expect("delete");
    assert_eq!(all(&store).len(), 0);
}

#[test]
fn deleted_text_is_in_no_file() {
    const SECRET: &str = "sentinel-window-title-to-forget";
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    let mut store = open(&path);
    record(&mut store, 0, 60, "kept");
    record(&mut store, 65, 120, SECRET);
    record(&mut store, 125, 180, "kept");
    store.finish().expect("finish");
    // A backup of the kind a migration leaves.
    fs::write(directory.path().join("db.backup-v1"), SECRET).expect("backup");

    let holds = || {
        fs::read_dir(directory.path())
            .expect("directory")
            .any(|entry| {
                let bytes = fs::read(entry.expect("entry").path()).expect("file");
                bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes())
            })
    };
    assert!(holds());
    store.delete_range(range(65, 125)).expect("delete");
    assert!(!holds());
}

#[test]
fn a_second_store_cannot_open_the_database() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    let store = open(&path);
    let second = Store::open(&path, CoalescerConfig::default());
    assert!(matches!(second, Err(StoreError::InUse)));
    drop(store);
    open(&path);
}

#[test]
fn a_newer_schema_is_refused() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    drop(open(&path));
    // The schema version is the big-endian integer at byte 60 of the header.
    // The log is empty after a clean close, so the header is current.
    let mut bytes = fs::read(&path).expect("database");
    bytes[60..64].copy_from_slice(&99_u32.to_be_bytes());
    fs::write(&path, bytes).expect("write");
    let result = Store::open(&path, CoalescerConfig::default());
    assert!(matches!(
        result,
        Err(StoreError::NewerSchema { found: 99, .. })
    ));
}

#[test]
fn a_negative_schema_version_is_damage_not_a_newer_database() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    drop(open(&path));
    let mut bytes = fs::read(&path).expect("database");
    bytes[60..64].copy_from_slice(&(-1_i32).to_be_bytes());
    fs::write(&path, bytes).expect("write");
    let error = Store::open(&path, CoalescerConfig::default()).expect_err("damaged");
    assert!(matches!(error, StoreError::DamagedSchema { found: -1 }));
    let message = error.to_string();
    assert!(message.contains("damaged"), "{message}");
    assert!(!message.contains("newer"), "{message}");
}

#[test]
fn a_time_that_cannot_be_stored_is_not_taken() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let mut store = open(&directory.path().join("db"));
    let mut far = snapshot(0, "far");
    far.at = Timestamp::new(
        "3000-01-01T00:00:00Z".parse().expect("time"),
        Zone::fixed(0).expect("zone"),
    );
    assert!(matches!(
        store.record(far.into()),
        Err(StoreError::TimeOutOfRange)
    ));
    record(&mut store, 0, 10, "near");
    assert_eq!(intervals(&all(&store)), [range(0, 10)]);
}

#[test]
fn a_span_whose_end_cannot_be_stored_is_not_taken() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let mut store = open(&directory.path().join("db"));
    record(&mut store, 0, 10, "near");
    store.finish().expect("finish");
    let before = all(&store);
    // Both inputs are at times that can be stored, but 10 seconds on the
    // monotonic clock after the first put the end of its span after the
    // latest storable time.
    let late = |wall: &str, mono: u64| {
        let mut input = snapshot(0, "late");
        input.at = Timestamp::new(wall.parse().expect("time"), Zone::fixed(0).expect("zone"));
        input.mono = MonotonicInstant::new(Duration::from_secs(mono));
        input
    };
    store
        .record(late("2262-04-11T23:47:10Z", 1_000).into())
        .expect("first");
    let held = store.open_span();
    for _ in 0..2 {
        assert!(matches!(
            store.record(late("2262-04-11T23:47:11Z", 1_010).into()),
            Err(StoreError::TimeOutOfRange)
        ));
    }
    // Nothing was taken: the run is as it was, and the store is not stuck. An
    // input taken in spite of the error would end the run with a span that
    // can never be written, and fail every call after it.
    assert_eq!(store.open_span(), held);
    let mut other = late("2262-04-11T23:47:12Z", 1_001);
    other.window_title = Some("other".to_owned());
    store.record(other.into()).expect("later");
    store.finish().expect("finish");
    assert!(all(&store).len() > before.len());
}

#[test]
fn a_row_that_cannot_be_read_is_named_and_fails_the_read() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("db");
    let mut store = open(&path);
    record(&mut store, 0, 10, "a");
    store.finish().expect("finish");
    let id: i64 = {
        let connection = rusqlite::Connection::open(&path).expect("open");
        let id: i64 = connection
            .query_row("SELECT min(id) FROM raw_span", [], |row| row.get(0))
            .expect("id");
        let changed = connection
            .execute(
                "UPDATE raw_span SET zone_name = 'Not/AZone' WHERE id = ?1",
                [id],
            )
            .expect("corrupt");
        assert_eq!(changed, 1, "the test must corrupt exactly one row");
        id
    };
    let error = store.released_spans().expect_err("a corrupt row");
    assert!(
        matches!(error, StoreError::Corrupt { row: Some(row), column: "zone" } if row == id),
        "{error:?}"
    );
    assert!(error.to_string().contains(&format!("row {id}")));
}

#[cfg(unix)]
#[test]
fn the_files_are_readable_by_the_owner_only() {
    use std::os::unix::fs::PermissionsExt as _;

    let directory = tempfile::tempdir().expect("temporary directory");
    let nested = directory.path().join("Horarium");
    let path = nested.join("db");
    let mode = |p: &Path| fs::metadata(p).expect("file").permissions().mode() & 0o777;
    let mut store = open(&path);
    record(&mut store, 0, 10, "a");
    assert_eq!(mode(&nested), 0o700);
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(&nested.join("db-wal")), 0o600);

    drop(store);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("chmod");
    open(&path);
    assert_eq!(mode(&path), 0o600);
}

/// The parts of `span` outside `cut`.
fn subtract(span: Interval, cut: Interval) -> Vec<Interval> {
    [
        (span.start(), span.end().min(cut.start())),
        (span.start().max(cut.end()), span.end()),
    ]
    .into_iter()
    .filter(|(start, end)| start < end)
    .map(|(start, end)| Interval::new(start, end).expect("ordered"))
    .collect()
}

/// Pairwise disjoint, in time order.
fn disjoint(spans: &[Interval]) -> bool {
    spans
        .windows(2)
        .all(|pair| pair[0].end() <= pair[1].start())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn reads_never_count_the_same_time_twice(
        runs in prop::collection::vec((0_i64..1_000, 0_i64..40), 1..7),
        from in 0_i64..1_100,
        length in 0_i64..300,
    ) {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("db");
        // Each run is a restart, so a clock that jumps about is a clock set
        // back and forth between runs.
        for (start, length) in &runs {
            let mut store = open_with_limit(&path);
            record(&mut store, *start, start + length, "run");
            store.finish().expect("finish");
        }
        let store = open_with_limit(&path);
        let everything = range(0, 2_000);
        let full = store.spans_overlapping(everything).expect("read");
        prop_assert!(disjoint(&intervals(&full)));
        prop_assert!(disjoint(&intervals(&store.released_spans().expect("released"))));

        // A range read is the full read cut down to the spans that reach it.
        let cut = range(from, from + length);
        let expected: Vec<Interval> = intervals(&full)
            .into_iter()
            .filter(|span| span.intersection(&cut).is_some())
            .collect();
        let found = store.spans_overlapping(cut).expect("read");
        prop_assert_eq!(intervals(&found), expected);
    }

    #[test]
    fn a_deletion_removes_exactly_the_overlapping_time(
        from in 0_i64..200,
        length in 0_i64..200,
    ) {
        let directory = tempfile::tempdir().expect("temporary directory");
        let mut store = open(&directory.path().join("db"));
        // Adjacent spans, a hole from 60 to 100, then one more.
        record(&mut store, 0, 30, "a");
        record(&mut store, 35, 60, "b");
        store.finish().expect("finish");
        record(&mut store, 100, 150, "c");
        store.finish().expect("finish");
        let before = all(&store);
        prop_assert_eq!(before.len(), 3);
        let cut = range(from, from + length);

        store.delete_range(cut).expect("delete");
        let after = all(&store);
        let expected: Vec<Interval> = intervals(&before)
            .into_iter()
            .flat_map(|span| if cut.is_empty() { vec![span] } else { subtract(span, cut) })
            .collect();
        prop_assert_eq!(intervals(&after), expected);
        // What is left of a span says what the span said.
        for piece in &after {
            let origin = before
                .iter()
                .find(|raw| raw.span.intersection(&piece.span).is_some())
                .expect("a piece of an old span");
            prop_assert_eq!(&piece.content, &origin.content);
            prop_assert_eq!(piece.state, origin.state);
            prop_assert_eq!(piece.span.zone(), origin.span.zone());
        }
    }
}
