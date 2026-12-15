//! The acceptance criteria of issue #66, on a replay fixture and on synthetic
//! streams.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use horarium_collector_api::{
    AppRef, Catalog, CoalescerConfig, Exclusions, MonotonicInstant, ReplayCollector, ReportedState,
    Signals, Snapshot,
};
use horarium_commands::{
    Access, Automation, Recorder, RecordingState, STATUS_FILE_VERSION, StatusFile, status_file_path,
};
use horarium_model::{Timestamp, UtcInstant, Zone};
use tempfile::TempDir;

fn database(directory: &TempDir) -> PathBuf {
    directory.path().join("horarium.db")
}

fn open(path: &Path) -> Recorder {
    Recorder::open(
        path,
        CoalescerConfig::default(),
        Catalog::default(),
        Exclusions::built_in(),
    )
    .expect("open")
}

fn timestamp(at: &str) -> Timestamp {
    Timestamp::new(
        at.parse().expect("time"),
        Zone::iana("Europe/Madrid").expect("zone"),
    )
}

/// Snapshots every 5 seconds, from `from` to `to` seconds after 08:00:00 UTC.
fn record(recorder: &mut Recorder, from: u64, to: u64, name: &str, title: &str) {
    let start: UtcInstant = "2027-03-01T08:00:00Z".parse().expect("time");
    for second in (from..=to).step_by(5) {
        let at = Timestamp::new(
            start + Duration::from_secs(second),
            Zone::iana("Europe/Madrid").expect("zone"),
        );
        let snapshot = Snapshot {
            at,
            mono: MonotonicInstant::new(Duration::from_secs(second)),
            idle_for: Duration::ZERO,
            app: AppRef {
                bundle_id: "com.example.editor".to_owned(),
                name: name.to_owned(),
            },
            window_title: Some(title.to_owned()),
            document: None,
            url: None,
            state: ReportedState::Active,
            signals: Signals::default(),
            private: false,
        };
        recorder.record(snapshot.into()).expect("record");
    }
}

struct Output {
    code: u8,
    out: String,
    err: String,
}

fn run(database: &Path, now: &str, args: &[&str]) -> Output {
    let mut all: Vec<OsString> = vec!["--database".into(), database.into()];
    all.extend(args.iter().map(OsString::from));
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = horarium_cli::run(&all, None, &timestamp(now), &mut out, &mut err);
    Output {
        code,
        out: String::from_utf8(out).expect("UTF-8"),
        err: String::from_utf8(err).expect("UTF-8"),
    }
}

fn status_file(written_at: &str) -> StatusFile {
    StatusFile {
        version: STATUS_FILE_VERSION,
        written_at: written_at.parse().expect("time"),
        pid: 4242,
        app_version: "0.0.0".to_owned(),
        state: RecordingState::Recording,
        accessibility: Access::Granted,
        automation: vec![Automation {
            browser: "com.example.browser".to_owned(),
            access: Access::Denied,
            checked_at: written_at.parse().expect("time"),
        }],
    }
}

/// Every file of `directory` with its content. `-shm` is an index that any
/// reader of a database in use writes its mark into, so only its presence
/// counts.
fn files(directory: &TempDir) -> BTreeMap<OsString, Vec<u8>> {
    fs::read_dir(directory.path())
        .expect("list")
        .map(|entry| {
            let entry = entry.expect("entry");
            let name = entry.file_name();
            let content = if name.to_string_lossy().ends_with("-shm") {
                Vec::new()
            } else {
                fs::read(entry.path()).expect("read")
            };
            (name, content)
        })
        .collect()
}

#[test]
fn today_json_of_a_replayed_day_is_the_expected_file() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let stream = ReplayCollector::open(root.join("../../fixtures/replay/excluded-app.jsonl"))
        .expect("fixture");
    let directory = TempDir::new().expect("directory");
    let path = database(&directory);
    let mut recorder = open(&path);
    for input in stream.inputs() {
        recorder.record(input.clone()).expect("record");
    }
    recorder.finish().expect("finish");
    drop(recorder);

    let before = files(&directory);
    let today = run(&path, "2027-03-01T08:02:30Z", &["today", "--json"]);
    assert_eq!((today.code, today.err.as_str()), (0, ""));
    let expected = root.join("tests/expected/excluded-app.today.json");
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        fs::write(&expected, &today.out).expect("write");
    }
    assert_eq!(
        today.out,
        fs::read_to_string(expected).expect("expected file")
    );
    assert_eq!(
        files(&directory),
        before,
        "a read changed or created a file"
    );
}

#[test]
fn reads_succeed_while_a_store_records_into_the_same_database() {
    let directory = TempDir::new().expect("directory");
    let path = database(&directory);
    let mut recorder = open(&path);
    record(&mut recorder, 0, 60, "Example Editor", "cart.rs");
    status_file("2027-03-01T08:01:00Z")
        .write(&status_file_path(&path))
        .expect("status file");

    let status = run(&path, "2027-03-01T08:01:02Z", &["status"]);
    assert_eq!((status.code, status.err.as_str()), (0, ""));
    assert_eq!(
        status.out,
        "recording\nnow: Example Editor: cart.rs\ntoday 2027-03-01: 0:01:00\n"
    );
    let today = run(&path, "2027-03-01T08:01:02Z", &["today"]);
    assert_eq!(today.code, 0, "{}", today.err);
    assert!(
        today.out.contains("0:01:00  Example Editor  cart.rs"),
        "{}",
        today.out
    );
    let doctor = run(&path, "2027-03-01T08:01:02Z", &["doctor"]);
    assert_eq!(doctor.code, 0, "{}", doctor.out);
    assert!(
        doctor
            .out
            .contains("automation com.example.browser: denied")
    );

    // The recorder goes on, and the next read sees it.
    record(&mut recorder, 65, 120, "Example Editor", "cart.rs");
    let today = run(&path, "2027-03-01T08:02:00Z", &["today"]);
    assert!(today.out.contains("total 0:02:00"), "{}", today.out);
    recorder.finish().expect("finish");
}

#[test]
fn status_says_when_the_collector_has_gone_silent() {
    let directory = TempDir::new().expect("directory");
    let path = database(&directory);
    let mut recorder = open(&path);
    // Last snapshot at 08:01:00. The span stays open.
    record(&mut recorder, 0, 60, "Example Editor", "cart.rs");
    let now = "2027-03-01T08:01:20Z";
    status_file(now)
        .write(&status_file_path(&path))
        .expect("status file");

    let status = run(&path, now, &["status"]);
    assert_eq!((status.code, status.err.as_str()), (0, ""));
    assert_eq!(
        status.out,
        "recording, but no input for 20 s\nnow: Example Editor: cart.rs\ntoday 2027-03-01: 0:01:00\n"
    );
}

#[test]
fn a_reader_in_a_loop_does_not_break_recording() {
    let directory = TempDir::new().expect("directory");
    let path = database(&directory);
    let mut recorder = open(&path);
    record(&mut recorder, 0, 5, "Example Editor", "a");
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            for _ in 0..200 {
                let today = run(&path, "2027-03-01T09:00:00Z", &["today"]);
                assert_eq!(today.code, 0, "{}", today.err);
            }
        });
        record(&mut recorder, 10, 1000, "Example Editor", "a");
        reader.join().expect("reader");
    });
}

#[test]
fn escape_sequences_do_not_reach_the_terminal() {
    let directory = TempDir::new().expect("directory");
    let path = database(&directory);
    let mut recorder = open(&path);
    record(
        &mut recorder,
        0,
        60,
        "Ex\u{7}ample",
        "\u{1b}]0;x\u{7}\u{1b}[31mred\u{9b}2J\u{202e}\u{200f}\u{61c}\u{200e}\nend",
    );
    status_file("2027-03-01T08:01:00Z")
        .write(&status_file_path(&path))
        .expect("status file");
    for args in [&["today"][..], &["today", "--json"], &["status"]] {
        let output = run(&path, "2027-03-01T08:01:00Z", args);
        assert_eq!(output.code, 0, "{}", output.err);
        assert!(output.out.contains("]0;x[31mred2Jend"), "{}", output.out);
        assert!(output.out.contains("Example"));
        let bad = |c: char| {
            (c.is_control() && c != '\n')
                || matches!(c, '\u{202e}' | '\u{200f}' | '\u{61c}' | '\u{200e}')
        };
        assert!(!output.out.chars().any(bad), "{:?}", output.out);
        assert!(!output.out.contains("\\u00"), "{}", output.out);
    }
}

/// Sets the schema version, keeping the log files as a `Store` does.
fn set_version(path: &Path, version: i64) {
    let connection = rusqlite::Connection::open(path).expect("open");
    let mut persist = 1;
    connection
        .file_control(
            Some(rusqlite::MAIN_DB),
            rusqlite::FileControl::PersistWal(&mut persist),
        )
        .expect("persist");
    connection
        .pragma_update(None, "user_version", version)
        .expect("version");
}

#[test]
fn another_schema_is_reported_and_nothing_is_written() {
    for (version, expected) in [
        (7, "schema version 7, newer than the supported 2"),
        (
            0,
            "schema version 0, older than the supported 2: start Horarium to migrate it",
        ),
    ] {
        let directory = TempDir::new().expect("directory");
        let path = database(&directory);
        drop(open(&path));
        set_version(&path, version);
        let before = files(&directory);
        for command in ["status", "today", "doctor"] {
            let output = run(&path, "2027-03-01T09:00:00Z", &[command]);
            assert_eq!(output.code, 1, "{command}");
            let text = output.out + &output.err;
            assert!(text.contains(expected), "{command}: {text}");
        }
        assert_eq!(files(&directory), before);
    }
}

#[test]
fn a_missing_database_is_a_clear_problem_and_stays_missing() {
    let directory = TempDir::new().expect("directory");
    let path = database(&directory);
    let doctor = run(&path, "2027-03-01T09:00:00Z", &["doctor"]);
    assert_eq!(doctor.code, 1);
    assert!(
        doctor.out.contains("PROBLEM there is no database"),
        "{}",
        doctor.out
    );
    assert!(
        doctor
            .out
            .contains("PROBLEM status file: missing; app not running or stale"),
        "{}",
        doctor.out
    );
    assert_eq!(run(&path, "2027-03-01T09:00:00Z", &["today"]).code, 1);
    assert!(files(&directory).is_empty());
}

#[test]
fn a_database_copied_without_its_log_files_is_not_touched() {
    let directory = TempDir::new().expect("directory");
    let path = database(&directory);
    drop(open(&path));
    let copy = TempDir::new().expect("directory");
    fs::copy(&path, database(&copy)).expect("copy");
    let before = files(&copy);
    let doctor = run(&database(&copy), "2027-03-01T09:00:00Z", &["doctor"]);
    assert_eq!(doctor.code, 1);
    assert!(doctor.out.contains("no log files"), "{}", doctor.out);
    assert_eq!(files(&copy), before);
}

#[test]
fn a_stale_status_file_means_the_app_is_not_running() {
    let directory = TempDir::new().expect("directory");
    let path = database(&directory);
    let mut recorder = open(&path);
    record(&mut recorder, 0, 60, "Example Editor", "a");
    drop(recorder);
    status_file("2027-03-01T08:01:00Z")
        .write(&status_file_path(&path))
        .expect("status file");

    let doctor = run(&path, "2027-03-01T08:01:31Z", &["doctor"]);
    assert_eq!(doctor.code, 1);
    assert!(
        doctor.out.contains("app not running or stale"),
        "{}",
        doctor.out
    );
    assert!(
        doctor.out.contains("newest span: ended 0:00:31 ago"),
        "{}",
        doctor.out
    );
    let status = run(&path, "2027-03-01T08:01:31Z", &["status"]);
    assert_eq!(status.code, 0);
    assert!(status.out.starts_with("not recording"), "{}", status.out);
    assert!(!status.out.contains("now:"), "{}", status.out);
}

/// Through a link to the database, the status file is the one next to the
/// database itself, where the app writes it.
#[cfg(unix)]
#[test]
fn a_linked_database_finds_the_status_file_of_its_target() {
    let directory = TempDir::new().expect("directory");
    let path = database(&directory);
    let mut recorder = open(&path);
    record(&mut recorder, 0, 60, "Example Editor", "a");
    status_file("2027-03-01T08:01:00Z")
        .write(&directory.path().join("horarium.db.status.json"))
        .expect("status file");
    let elsewhere = TempDir::new().expect("directory");
    let link = elsewhere.path().join("link.db");
    std::os::unix::fs::symlink(&path, &link).expect("link");

    assert_eq!(status_file_path(&link), status_file_path(&path));
    let status = run(&link, "2027-03-01T08:01:00Z", &["status"]);
    assert_eq!(status.code, 0, "{}", status.err);
    assert!(status.out.starts_with("recording"), "{}", status.out);
}

#[test]
fn doctor_reports_a_denied_permission_open_modes_and_a_damaged_status_file() {
    let directory = TempDir::new().expect("directory");
    let path = database(&directory);
    drop(open(&path));
    let mut file = status_file("2027-03-01T09:00:00Z");
    file.accessibility = Access::Denied;
    file.write(&status_file_path(&path)).expect("status file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |path: &Path| fs::metadata(path).expect("file").permissions().mode() & 0o777;
        assert_eq!(mode(&status_file_path(&path)), 0o600);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("mode");
    }
    let doctor = run(&path, "2027-03-01T09:00:00Z", &["doctor"]);
    assert_eq!(doctor.code, 1);
    assert!(
        doctor.out.contains("PROBLEM accessibility: denied"),
        "{}",
        doctor.out
    );
    #[cfg(unix)]
    assert!(
        doctor.out.contains("PROBLEM permissions: 644"),
        "{}",
        doctor.out
    );

    fs::write(status_file_path(&path), "{\"version\": 2}").expect("write");
    let doctor = run(&path, "2027-03-01T09:00:00Z", &["doctor"]);
    assert!(
        doctor.out.contains("has version 2, not 1"),
        "{}",
        doctor.out
    );
    fs::write(status_file_path(&path), "not JSON").expect("write");
    let doctor = run(&path, "2027-03-01T09:00:00Z", &["doctor"]);
    assert!(
        doctor.out.contains("status file is damaged"),
        "{}",
        doctor.out
    );
}

/// A pipe whose reader has gone.
struct Closed;

impl std::io::Write for Closed {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }
}

#[test]
fn a_closed_pipe_does_not_hide_what_doctor_found() {
    let directory = TempDir::new().expect("directory");
    let path = database(&directory);
    let run = |command: &str| {
        let args = ["--database".into(), path.clone().into(), command.into()];
        let now = timestamp("2027-03-01T09:00:00Z");
        horarium_cli::run(&args, None, &now, &mut Closed, &mut Vec::new())
    };
    assert_eq!(run("doctor"), 1);
    drop(open(&path));
    assert_eq!(run("today"), 0);
}

#[test]
fn unknown_arguments_print_the_usage() {
    let directory = TempDir::new().expect("directory");
    for args in [
        &[][..],
        &["report"],
        &["status", "--json"],
        &["today", "doctor"],
    ] {
        let output = run(&database(&directory), "2027-03-01T09:00:00Z", args);
        assert_eq!(output.code, 2, "{args:?}");
        assert!(output.err.starts_with("usage:"));
    }
}
