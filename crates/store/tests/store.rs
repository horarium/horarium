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

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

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
