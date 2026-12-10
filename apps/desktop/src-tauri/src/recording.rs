//! Recording the day: a collector feeds the recorder of the command layer, and
//! the menu reads the total back. It makes no system call.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use horarium_collector_api::{Catalog, CoalescerConfig, Collector, Exclusions, Input, Permission};
use horarium_collector_macos::browser;
use horarium_commands::{Recorder, StoreError};
use horarium_model::{Timestamp, UtcInstant, Zone};

use crate::status_file;

const NO_TOTAL: &str = "Today: —";
/// A failed read says nothing about saving, so it is not a [`View::trouble`].
const UNREADABLE_TOTAL: &str = "Today: cannot read the database";
const ACCESSIBILITY_NEEDED: &str = "Accessibility needed";

/// What the collector's thread and the menu share.
#[derive(Default)]
struct Shared {
    /// `None` when the database could not be opened, and after the stop.
    recorder: Option<Recorder>,
    /// The zone of the latest input, which tells what "today" is.
    zone: Option<Zone>,
    /// The latest input could not be written.
    write_failed: bool,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the menu shows.
#[derive(Debug, PartialEq, Eq)]
pub struct View {
    /// The label of the total, such as "Today: 3 h 12 min".
    pub today: String,
    /// Window titles cannot be read.
    pub accessibility_needed: bool,
    /// Why nothing is being saved.
    pub trouble: Option<&'static str>,
}

impl View {
    /// The lines under the total.
    pub fn notices(&self) -> Vec<&'static str> {
        self.accessibility_needed
            .then_some(ACCESSIBILITY_NEEDED)
            .into_iter()
            .chain(self.trouble)
            .collect()
    }
}

/// A running recording.
pub struct Recording<C> {
    /// `None` when nothing is being collected.
    collector: Option<C>,
    shared: Arc<Mutex<Shared>>,
    /// Why recording did not start.
    failure: Option<&'static str>,
    status_file: PathBuf,
}

impl<C: Collector> Recording<C> {
    /// Opens the database at `database` and subscribes to `collector`. If
    /// either fails, nothing is recorded and [`Recording::view`] says why.
    pub fn start(database: &Path, mut collector: C) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        // The catalog has no say yet: the collector reports no addresses.
        let recorder = Recorder::open(
            database,
            CoalescerConfig::default(),
            Catalog::default(),
            Exclusions::built_in(),
        );
        let failure = match recorder {
            Ok(recorder) => {
                lock(&shared).recorder = Some(recorder);
                let sink = Arc::clone(&shared);
                // The lock is not held here: a collector may call the sink
                // before `subscribe` returns.
                match collector.subscribe(Box::new(move |input| record(&sink, input))) {
                    Ok(()) => None,
                    Err(error) => {
                        eprintln!("failed to start collecting: {error}");
                        // Releases the database and its lock, so that an
                        // instance started later can record.
                        let recorder = lock(&shared).recorder.take();
                        if let Some(mut recorder) = recorder
                            && let Err(error) = recorder.finish()
                        {
                            eprintln!("failed to save the last record: {error}");
                        }
                        Some("Not recording: collection did not start")
                    }
                }
            }
            Err(error) => {
                eprintln!("failed to open the database: {error}");
                Some(match error {
                    StoreError::InUse => "Not recording: Horarium is already running",
                    StoreError::NewerSchema { .. } => {
                        "Not recording: the database is from a newer Horarium"
                    }
                    _ => "Not recording: cannot open the database",
                })
            }
        };
        Self {
            collector: failure.is_none().then_some(collector),
            shared,
            failure,
            status_file: horarium_commands::status_file_path(database),
        }
    }

    /// Writes the status file. Nothing is written by an app that does not
    /// record: the file may be another instance's, and one that goes stale
    /// tells the reader that nothing is being recorded.
    pub fn report(&self, now: UtcInstant) {
        let Some(collector) = &self.collector else {
            return;
        };
        if lock(&self.shared).write_failed {
            return;
        }
        let denied = collector.permissions().accessibility == Permission::Denied;
        if let Err(error) = status_file::write(&self.status_file, now, denied) {
            eprintln!("failed to write the status file: {error}");
        }
    }

    /// The total of the day that `now` falls on in the recording zone, and what
    /// is wrong.
    pub fn view(&self, now: UtcInstant) -> View {
        let accessibility_needed = self
            .collector
            .as_ref()
            .is_some_and(|c| c.permissions().accessibility == Permission::Denied);
        let shared = lock(&self.shared);
        let trouble = self.failure.or_else(|| {
            shared
                .write_failed
                .then_some("Not recording: cannot write the database")
        });
        let mut today = NO_TOTAL.to_owned();
        if let (Some(recorder), Some(zone)) = (&shared.recorder, &shared.zone) {
            match recorder.status(&Timestamp::new(now, zone.clone())) {
                Ok(status) => today = label(status.today_total),
                Err(error) => {
                    eprintln!("failed to read the total: {error}");
                    UNREADABLE_TOTAL.clone_into(&mut today);
                }
            }
        }
        View {
            today,
            accessibility_needed,
            trouble,
        }
    }

    /// Stops collecting, releases the open span and closes the database.
    pub fn stop(&mut self) {
        // Dropping the collector waits for its closing input, which takes the
        // lock, so it comes first.
        let was_recording = self.collector.take().is_some();
        let recorder = lock(&self.shared).recorder.take();
        if let Some(mut recorder) = recorder
            && let Err(error) = recorder.finish()
        {
            eprintln!("failed to save the last record: {error}");
        }
        // Without it the app counts as not running at once, not after the file
        // has gone stale.
        if was_recording
            && let Err(error) = std::fs::remove_file(&self.status_file)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("failed to remove the status file: {error}");
        }
    }
}

/// Leaves only the application of a browser window. The maintainer decided on
/// pull request #83 that where private windows cannot be told apart, the
/// application alone is recorded. The collector now applies that rule itself
/// (ADR-0014); issue #99 removes this guard and lets it decide.
fn withhold_browser_window(input: &mut Input) {
    if let Input::Snapshot(snapshot) = input
        && browser(&snapshot.app.bundle_id).is_some()
    {
        snapshot.window_title = None;
        snapshot.document = None;
        snapshot.url = None;
    }
}

/// The sink of the collector.
fn record(shared: &Mutex<Shared>, mut input: Input) {
    withhold_browser_window(&mut input);
    let mut shared = lock(shared);
    shared.zone = Some(match &input {
        Input::Snapshot(snapshot) => snapshot.at.zone().clone(),
        Input::Gap { at, .. } => at.zone().clone(),
    });
    let Some(recorder) = shared.recorder.as_mut() else {
        return;
    };
    let result = recorder.record(input);
    // Said once, not with every input while it lasts.
    if let Err(error) = &result
        && !shared.write_failed
    {
        eprintln!("failed to record: {error}");
    }
    shared.write_failed = result.is_err();
}

/// "Today: 59 min", "Today: 1 h 0 min": whole minutes, rounded down, as the UI
/// formats a duration.
fn label(total: Duration) -> String {
    let minutes = total.as_secs() / 60;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("Today: {minutes} min"),
        (hours, minutes) => format!("Today: {hours} h {minutes} min"),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use horarium_collector_api::{
        AppRef, CollectorError, MonotonicInstant, PermissionReport, ReplayCollector, ReportedState,
        Signals, Snapshot, SnapshotSink,
    };
    use tempfile::TempDir;

    use super::*;

    fn instant(at: &str) -> UtcInstant {
        at.parse().expect("time")
    }

    fn input_time(second: u64) -> Timestamp {
        let at = instant("2026-03-02T09:00:00Z") + Duration::from_secs(second);
        Timestamp::new(at, Zone::iana("Europe/Madrid").expect("zone"))
    }

    fn input(second: u64) -> Input {
        Snapshot {
            at: input_time(second),
            mono: MonotonicInstant::new(Duration::from_secs(second)),
            idle_for: Duration::ZERO,
            app: AppRef {
                bundle_id: "com.example.editor".to_owned(),
                name: "Example Editor".to_owned(),
            },
            window_title: None,
            document: None,
            url: None,
            state: ReportedState::Active,
            signals: Signals::default(),
            private: false,
        }
        .into()
    }

    /// Delivers two minutes of work and, like `MacCollector`, one more input
    /// when it is dropped.
    #[derive(Default)]
    struct Live {
        sink: Option<SnapshotSink>,
        denied: bool,
    }

    impl Collector for Live {
        fn subscribe(&mut self, mut sink: SnapshotSink) -> Result<(), CollectorError> {
            for second in (0..=120).step_by(3) {
                sink(input(second));
            }
            self.sink = Some(sink);
            Ok(())
        }

        fn permissions(&self) -> PermissionReport {
            PermissionReport {
                accessibility: if self.denied {
                    Permission::Denied
                } else {
                    Permission::Granted
                },
                automation: Vec::new(),
            }
        }
    }

    impl Drop for Live {
        fn drop(&mut self) {
            if let Some(sink) = &mut self.sink {
                sink(input(123));
            }
        }
    }

    fn database(directory: &TempDir) -> std::path::PathBuf {
        directory.path().join("Horarium").join("horarium.db")
    }

    fn total<C: Collector>(recording: &Recording<C>, now: &str) -> Duration {
        let shared = lock(&recording.shared);
        let zone = shared.zone.clone().expect("an input was seen");
        shared
            .recorder
            .as_ref()
            .expect("recording")
            .status(&Timestamp::new(instant(now), zone))
            .expect("status")
            .today_total
    }

    #[test]
    fn a_replayed_stream_is_stored_and_the_label_matches_status() {
        let directory = TempDir::new().expect("directory");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/replay/excluded-app.jsonl");
        let stream = ReplayCollector::open(fixture).expect("fixture");
        let last = stream.inputs().last().expect("inputs");
        let now = match last {
            Input::Snapshot(snapshot) => snapshot.at.instant(),
            Input::Gap { at, .. } => at.instant(),
        };
        let mut recording = Recording::start(&database(&directory), stream);

        let view = recording.view(now);
        let expected = total(&recording, &now.to_string());
        assert!(expected >= Duration::from_mins(1), "{expected:?}");
        assert_eq!(view.today, label(expected));
        assert_eq!(view.notices(), Vec::<&str>::new());

        // The spans are in the database: a new run reads the same day.
        recording.stop();
        let again = Recorder::open(
            database(&directory),
            CoalescerConfig::default(),
            Catalog::default(),
            Exclusions::built_in(),
        )
        .expect("reopen");
        let zone = lock(&recording.shared).zone.clone().expect("zone");
        let status = again.status(&Timestamp::new(now, zone)).expect("status");
        assert_eq!(status.today_total, expected);
    }

    #[test]
    fn stopping_stores_what_the_collector_sends_last() {
        let directory = TempDir::new().expect("directory");
        let mut recording = Recording::start(&database(&directory), Live::default());
        recording.stop();

        let again = Recorder::open(
            database(&directory),
            CoalescerConfig::default(),
            Catalog::default(),
            Exclusions::built_in(),
        )
        .expect("reopen");
        let now = input_time(123);
        assert_eq!(
            again.today(&now).expect("today").total,
            Duration::from_secs(123)
        );
    }

    #[test]
    fn missing_accessibility_is_said_and_recording_goes_on() {
        let directory = TempDir::new().expect("directory");
        let mut collector = Live::default();
        collector.denied = true;
        let recording = Recording::start(&database(&directory), collector);
        let view = recording.view(instant("2026-03-02T09:02:00Z"));
        assert_eq!(view.today, "Today: 2 min");
        assert_eq!(view.notices(), [ACCESSIBILITY_NEEDED]);
        assert_eq!(view.trouble, None);
    }

    #[test]
    fn a_second_instance_does_not_record() {
        let directory = TempDir::new().expect("directory");
        let _first = Recording::start(&database(&directory), Live::default());
        let second = Recording::start(&database(&directory), Live::default());
        let view = second.view(instant("2026-03-02T09:02:00Z"));
        assert_eq!(view.today, NO_TOTAL);
        assert_eq!(
            view.notices(),
            ["Not recording: Horarium is already running"]
        );
    }

    /// Refuses to start, like the collector of a system that is not supported.
    struct Refusing;

    impl Collector for Refusing {
        fn subscribe(&mut self, _: SnapshotSink) -> Result<(), CollectorError> {
            Err(CollectorError::Unavailable("synthetic".into()))
        }

        fn permissions(&self) -> PermissionReport {
            PermissionReport {
                accessibility: Permission::NotRequired,
                automation: Vec::new(),
            }
        }
    }

    #[test]
    fn a_collector_that_does_not_start_releases_the_database() {
        let directory = TempDir::new().expect("directory");
        let failed = Recording::start(&database(&directory), Refusing);
        assert_eq!(
            failed.view(instant("2026-03-02T09:02:00Z")).trouble,
            Some("Not recording: collection did not start")
        );
        let next = Recording::start(&database(&directory), Live::default());
        let view = next.view(instant("2026-03-02T09:02:00Z"));
        assert_eq!(view.trouble, None);
        assert_eq!(view.today, "Today: 2 min");
    }

    #[test]
    fn a_newer_database_is_left_alone() {
        let directory = TempDir::new().expect("directory");
        let path = database(&directory);
        Recording::start(&path, Live::default()).stop();
        // `user_version`, the schema version, is at byte 60 of an SQLite file.
        let mut bytes = fs::read(&path).expect("database");
        bytes[60..64].copy_from_slice(&1000_u32.to_be_bytes());
        fs::write(&path, &bytes).expect("write");

        let recording = Recording::start(&path, Live::default());
        assert_eq!(
            recording.view(instant("2026-03-02T09:02:00Z")).trouble,
            Some("Not recording: the database is from a newer Horarium")
        );
        assert_eq!(fs::read(&path).expect("database"), bytes);
    }

    #[test]
    fn a_browser_window_is_recorded_as_the_application_alone() {
        let directory = TempDir::new().expect("directory");
        let mut recording = Recording::start(&database(&directory), Live::default());
        let windows = [
            (130, "com.apple.Safari"),
            (140, "com.example.editor"),
            // Gives the editor's window a length.
            (150, "com.apple.Safari"),
        ];
        for (second, bundle_id) in windows {
            let Input::Snapshot(mut snapshot) = input(second) else {
                unreachable!("a snapshot");
            };
            snapshot.app.bundle_id = bundle_id.to_owned();
            snapshot.window_title = Some("Synthetic page".to_owned());
            record(&recording.shared, Input::Snapshot(snapshot));
        }
        recording.stop();

        let again = Recorder::open(
            database(&directory),
            CoalescerConfig::default(),
            Catalog::default(),
            Exclusions::built_in(),
        )
        .expect("reopen");
        let rows = again.today(&input_time(150)).expect("today").rows;
        let titled: Vec<&str> = rows
            .iter()
            .filter(|row| row.window_title.is_some())
            .map(|row| row.app.bundle_id.as_str())
            .collect();
        assert!(
            rows.iter()
                .any(|row| row.app.bundle_id == "com.apple.Safari")
        );
        assert_eq!(titled, ["com.example.editor"]);
    }

    #[test]
    fn the_status_file_is_written_by_the_recording_instance_only() {
        let directory = TempDir::new().expect("directory");
        let path = directory.path().join("Horarium/horarium.db.status.json");
        let mut first = Recording::start(&database(&directory), Live::default());
        first.report(instant("2026-03-02T09:02:00Z"));
        let written = fs::read_to_string(&path).expect("status file");
        let status: serde_json::Value = serde_json::from_str(&written).expect("JSON");
        assert_eq!(
            status,
            serde_json::json!({
                "version": 1,
                "written_at": "2026-03-02T09:02:00Z",
                "pid": std::process::id(),
                "app_version": "0.0.0",
                "state": "recording",
                "accessibility": "granted",
                "automation": [],
            })
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&path).expect("metadata").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        let mut second = Recording::start(&database(&directory), Live::default());
        second.report(instant("2026-03-02T09:03:00Z"));
        second.stop();
        assert_eq!(fs::read_to_string(&path).expect("status file"), written);

        first.stop();
        assert!(!path.exists());
    }

    /// Through a link to the database, the status file goes next to the
    /// link's target, where `horarium status` looks for it.
    #[cfg(unix)]
    #[test]
    fn a_linked_database_gets_the_status_file_of_its_target() {
        let directory = TempDir::new().expect("directory");
        let target = directory.path().join("elsewhere").join("data.db");
        fs::create_dir_all(target.parent().expect("parent")).expect("directory");
        let link = database(&directory);
        fs::create_dir_all(link.parent().expect("parent")).expect("directory");
        std::os::unix::fs::symlink(&target, &link).expect("link");

        let mut recording = Recording::start(&link, Live::default());
        recording.report(instant("2026-03-02T09:02:00Z"));
        let status_file = horarium_commands::status_file_path(&link);
        assert!(status_file.starts_with(fs::canonicalize(directory.path()).expect("path")));
        assert_eq!(
            status_file.file_name(),
            Some("data.db.status.json".as_ref())
        );
        assert!(status_file.exists());

        recording.stop();
        assert!(!status_file.exists());
    }

    #[test]
    fn the_label_has_whole_minutes() {
        for (seconds, text) in [
            (0, "Today: 0 min"),
            (59, "Today: 0 min"),
            (3599, "Today: 59 min"),
            (3600, "Today: 1 h 0 min"),
            (11_520, "Today: 3 h 12 min"),
        ] {
            assert_eq!(label(Duration::from_secs(seconds)), text);
        }
    }
}
