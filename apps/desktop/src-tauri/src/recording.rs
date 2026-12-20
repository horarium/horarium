//! Recording the day: a collector feeds the recorder of the command layer, and
//! the menu reads the total back. It makes no system call.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use horarium_collector_api::{
    Automation, Catalog, CoalescerConfig, Collector, Input, Permission, PermissionReport,
    PrivateUnknownReason,
};
use horarium_commands::{
    Access, Automation as BrowserAccess, Recorder, RecordingState, STATUS_FILE_VERSION, StatusFile,
    StoreError,
};
use horarium_model::{Timestamp, UtcInstant, Zone};

use crate::today::TodayView;

const NO_TOTAL: &str = "Today: —";
/// A failed read says nothing about saving, so it is not a [`View::trouble`].
const UNREADABLE_TOTAL: &str = "Today: cannot read the database";
/// What the window says when the day cannot be read.
const UNREADABLE: &str = "Cannot read the database";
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
    pub trouble: Option<String>,
}

impl View {
    /// The lines under the total.
    pub fn notices(&self) -> Vec<String> {
        self.accessibility_needed
            .then(|| ACCESSIBILITY_NEEDED.to_owned())
            .into_iter()
            .chain(self.trouble.clone())
            .collect()
    }
}

/// A running recording.
pub struct Recording<C> {
    /// `None` when nothing is being collected.
    collector: Option<C>,
    shared: Arc<Mutex<Shared>>,
    /// Why recording did not start.
    failure: Option<String>,
    status_file: PathBuf,
    /// Set once the status file is to be removed for good.
    stopped: Arc<AtomicBool>,
    /// The zone that tells what "today" is until a collector input names one.
    fallback_zone: fn(UtcInstant) -> Zone,
    methods: MethodReport,
}

/// What the status file says about the extraction methods (ADR-0019).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MethodReport {
    /// Bundle identifiers of the applications `ax_field` is on for.
    pub ax_field: Vec<String>,
    /// What is wrong with the settings.
    pub problems: Vec<String>,
}

impl<C: Collector> Recording<C> {
    /// Opens the database at `database`, runs `before_subscribe` and
    /// subscribes to `collector`. What is recorded skips the built-in
    /// exclusions and those in the user's own file next to the database
    /// (ADR-0012). If that file cannot be used, the database cannot be opened
    /// or the collector does not start, nothing is recorded and [`Tick::view`]
    /// says why; `before_subscribe` runs only once the first two have
    /// succeeded. `fallback_zone` tells what "today" is before the collector's
    /// first input.
    pub fn start(
        database: &Path,
        mut collector: C,
        before_subscribe: impl FnOnce(),
        fallback_zone: fn(UtcInstant) -> Zone,
    ) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        // An unusable file is never an empty list: without it the app would
        // record what the user excluded.
        let exclusions = match horarium_commands::load_exclusions(
            &horarium_commands::exclusions_file_path(database),
        ) {
            Ok(exclusions) => exclusions,
            Err(error) => {
                eprintln!("failed to load the exclusion list: {error}");
                return Self {
                    collector: None,
                    shared,
                    failure: Some(format!("Not recording: {error}")),
                    status_file: horarium_commands::status_file_path(database),
                    stopped: Arc::new(AtomicBool::new(false)),
                    fallback_zone,
                    methods: MethodReport::default(),
                };
            }
        };
        // The catalog has no say yet: it is empty.
        let recorder = Recorder::open(
            database,
            CoalescerConfig::default(),
            Catalog::default(),
            exclusions,
        );
        let failure = match recorder {
            Ok(recorder) => {
                lock(&shared).recorder = Some(recorder);
                // Only the instance that records may ask for permissions.
                before_subscribe();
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
                        Some("Not recording: collection did not start".to_owned())
                    }
                }
            }
            Err(error) => {
                eprintln!("failed to open the database: {error}");
                Some(
                    match error {
                        StoreError::InUse => "Not recording: Horarium is already running",
                        StoreError::NewerSchema { .. } => {
                            "Not recording: the database is from a newer Horarium"
                        }
                        _ => "Not recording: cannot open the database",
                    }
                    .to_owned(),
                )
            }
        };
        Self {
            collector: failure.is_none().then_some(collector),
            shared,
            failure,
            status_file: horarium_commands::status_file_path(database),
            stopped: Arc::new(AtomicBool::new(false)),
            fallback_zone,
            methods: MethodReport::default(),
        }
    }

    /// Says in the status file which methods are on and what is wrong with the
    /// settings.
    #[must_use]
    pub fn with_methods(mut self, methods: MethodReport) -> Self {
        self.methods = methods;
        self
    }

    /// Window titles cannot be read.
    pub fn accessibility_denied(&self) -> bool {
        self.collector
            .as_ref()
            .is_some_and(|c| c.permissions().accessibility == Permission::Denied)
    }

    /// The permissions the collector depends on, as the system says now.
    ///
    /// # Errors
    ///
    /// Why nothing is being collected, which is also why there is no answer.
    pub fn permissions(&self) -> Result<PermissionReport, String> {
        self.collector
            .as_ref()
            .map(Collector::permissions)
            .ok_or_else(|| {
                self.failure
                    .clone()
                    .unwrap_or_else(|| "Not recording".to_owned())
            })
    }

    /// What [`Tick`] needs, copied out, so that the caller can release its
    /// lock on the recording before the status file and the database are
    /// reached.
    pub fn tick(&self) -> Tick {
        Tick {
            permissions: self.collector.as_ref().map(Collector::permissions),
            shared: Arc::clone(&self.shared),
            stopped: Arc::clone(&self.stopped),
            failure: self.failure.clone(),
            status_file: self.status_file.clone(),
            fallback_zone: self.fallback_zone,
            methods: self.methods.clone(),
        }
    }

    /// What the window shows: the day that `now` falls on in the recording
    /// zone, or in the fallback zone before the first input, so that a day
    /// recorded before a restart shows at once.
    ///
    /// # Errors
    ///
    /// Why nothing is being recorded, or that the database cannot be read.
    pub fn today(&self, now: UtcInstant) -> Result<TodayView, String> {
        let shared = lock(&self.shared);
        let Some(recorder) = &shared.recorder else {
            return Err(self
                .failure
                .clone()
                .unwrap_or_else(|| "Not recording".to_owned()));
        };
        let zone = shared
            .zone
            .clone()
            .unwrap_or_else(|| (self.fallback_zone)(now));
        recorder
            .today(&Timestamp::new(now, zone))
            .map(TodayView::from)
            .map_err(|error| {
                eprintln!("failed to read today: {error}");
                UNREADABLE.to_owned()
            })
    }

    /// Stops collecting, releases the open span and closes the database.
    pub fn stop(&mut self) {
        // Dropping the collector waits for its closing input, which takes the
        // lock, so it comes first.
        let was_recording = self.collector.take().is_some();
        // Before the file is removed below: a report that writes later sees
        // the flag and takes its file away again.
        self.stopped.store(true, Ordering::SeqCst);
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

/// A copy of what the menu and the status file need, taken under the lock on
/// the recording and used without it: the status file is synced and the
/// database queried, and quitting must not wait behind that.
pub struct Tick {
    /// `None` when nothing is being collected.
    permissions: Option<PermissionReport>,
    shared: Arc<Mutex<Shared>>,
    stopped: Arc<AtomicBool>,
    failure: Option<String>,
    status_file: PathBuf,
    fallback_zone: fn(UtcInstant) -> Zone,
    methods: MethodReport,
}

impl Tick {
    /// Writes the status file. Nothing is written by an app that does not
    /// record: the file may be another instance's, and one that goes stale
    /// tells the reader that nothing is being recorded.
    pub fn report(&self, now: UtcInstant) {
        let Some(permissions) = &self.permissions else {
            return;
        };
        if lock(&self.shared).write_failed {
            return;
        }
        // No lock is held across the write, so that `stop` never waits for the
        // disk. Instead the flag is read again after it: a `stop` that came in
        // between has removed the file already or is about to, and either way
        // this report must not leave one behind.
        if self.stopped.load(Ordering::SeqCst) {
            return;
        }
        let status = status_file(permissions, &self.methods, now);
        if let Err(error) = status.write(&self.status_file) {
            eprintln!("failed to write the status file: {error}");
        }
        if self.stopped.load(Ordering::SeqCst)
            && let Err(error) = std::fs::remove_file(&self.status_file)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("failed to remove the status file: {error}");
        }
    }

    /// The total of the day that `now` falls on in the recording zone, and what
    /// is wrong. Before the first input the fallback zone is used, so a day
    /// recorded before a restart shows its total at once.
    pub fn view(&self, now: UtcInstant) -> View {
        let accessibility_needed = self
            .permissions
            .as_ref()
            .is_some_and(|p| p.accessibility == Permission::Denied);
        let shared = lock(&self.shared);
        let trouble = self.failure.clone().or_else(|| {
            shared
                .write_failed
                .then(|| "Not recording: cannot write the database".to_owned())
        });
        let mut today = NO_TOTAL.to_owned();
        if let Some(recorder) = &shared.recorder {
            let zone = shared
                .zone
                .clone()
                .unwrap_or_else(|| (self.fallback_zone)(now));
            match recorder.status(&Timestamp::new(now, zone)) {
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
}

/// What the app says about itself in the status file (ADR-0015). There is no
/// pause yet.
fn status_file(
    permissions: &PermissionReport,
    methods: &MethodReport,
    now: UtcInstant,
) -> StatusFile {
    StatusFile {
        version: STATUS_FILE_VERSION,
        written_at: now,
        pid: std::process::id(),
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        state: RecordingState::Recording,
        accessibility: match permissions.accessibility {
            Permission::Granted => Access::Granted,
            Permission::Denied => Access::Denied,
            // Not a macOS collector: there is no permission to report.
            Permission::NotRequired => Access::Unknown,
        },
        // A browser that is not installed was never asked: no entry.
        automation: permissions
            .automation
            .iter()
            .filter_map(|browser| {
                let access = match browser.state {
                    Automation::Granted => Access::Granted,
                    Automation::Denied => Access::Denied,
                    Automation::NotDetermined | Automation::Unknown => Access::Unknown,
                    Automation::NotInstalled => return None,
                };
                Some(BrowserAccess {
                    browser: browser.bundle_id.clone(),
                    access,
                    checked_at: now,
                })
            })
            .collect(),
        records_private: permissions
            .private_unknown
            .iter()
            // A browser whose Automation cannot be read is closed, and a closed
            // browser has no windows: the line says what is recorded now.
            .filter(|browser| {
                browser.recorded && browser.reason != PrivateUnknownReason::AutomationUnknown
            })
            .map(|browser| browser.bundle_id.clone())
            .collect(),
        ax_field: methods.ax_field.clone(),
        settings_problems: methods.problems.clone(),
    }
}

/// The sink of the collector.
fn record(shared: &Mutex<Shared>, input: Input) {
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
        AppRef, BrowserAutomation, CollectorError, MonotonicInstant, PermissionReport,
        PrivateUnknownBrowser, PrivateUnknownReason, ReplayCollector, ReportedState, Signals,
        Snapshot, SnapshotSink,
    };
    use tempfile::TempDir;

    use horarium_collector_api::Exclusions;

    use super::*;

    /// Starts with a fixed fallback zone, so that no test depends on the
    /// machine's.
    fn start<C: Collector>(database: &Path, collector: C) -> Recording<C> {
        start_asking(database, collector, || {})
    }

    fn start_asking<C: Collector>(
        database: &Path,
        collector: C,
        before_subscribe: impl FnOnce(),
    ) -> Recording<C> {
        Recording::start(database, collector, before_subscribe, |_| {
            Zone::iana("Europe/Madrid").expect("zone")
        })
    }

    impl<C: Collector> Recording<C> {
        fn report(&self, now: UtcInstant) {
            self.tick().report(now);
        }

        fn view(&self, now: UtcInstant) -> View {
            self.tick().view(now)
        }
    }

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
            method_field: None,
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
        automation: Vec<BrowserAutomation>,
        private_unknown: Vec<PrivateUnknownBrowser>,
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
                automation: self.automation.clone(),
                private_unknown: self.private_unknown.clone(),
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
        let mut recording = start(&database(&directory), stream);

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
    fn the_permissions_are_the_collectors_and_an_app_that_does_not_record_has_none() {
        let directory = TempDir::new().expect("directory");
        let mut collector = Live::default();
        collector.denied = true;
        collector.automation = vec![BrowserAutomation {
            bundle_id: "com.google.Chrome".to_owned(),
            state: Automation::NotDetermined,
        }];
        let mut recording = start(&database(&directory), collector);
        let report = recording.permissions().expect("permissions");
        assert_eq!(report.accessibility, Permission::Denied);
        assert_eq!(report.automation.len(), 1);
        assert!(recording.accessibility_denied());
        recording.stop();
        assert!(recording.permissions().is_err());
        assert!(!recording.accessibility_denied());
    }

    #[test]
    fn stopping_stores_what_the_collector_sends_last() {
        let directory = TempDir::new().expect("directory");
        let mut recording = start(&database(&directory), Live::default());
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

    /// Starts, and never sends an input.
    struct Silent;

    impl Collector for Silent {
        fn subscribe(&mut self, _: SnapshotSink) -> Result<(), CollectorError> {
            Ok(())
        }

        fn permissions(&self) -> PermissionReport {
            PermissionReport {
                accessibility: Permission::NotRequired,
                automation: Vec::new(),
                private_unknown: Vec::new(),
            }
        }
    }

    #[test]
    fn today_lists_the_rows_the_window_shows() {
        let directory = TempDir::new().expect("directory");
        let recording = start(&database(&directory), Live::default());
        let today = recording
            .today(instant("2026-03-02T09:02:00Z"))
            .expect("today");
        assert_eq!(today.total_seconds, 120);
        assert_eq!(today.rows.len(), 1);
        assert_eq!(today.rows[0].app, "Example Editor");
        assert_eq!(today.rows[0].title, None);
        assert_eq!(today.rows[0].duration_seconds, 120);
    }

    /// A restart in the middle of the day: the day's rows are in the database
    /// and the new collector has sent nothing yet.
    #[test]
    fn a_restart_shows_the_total_already_recorded_before_the_first_input() {
        let directory = TempDir::new().expect("directory");
        start(&database(&directory), Live::default()).stop();

        let now = instant("2026-03-02T09:05:00Z");
        let silent = start(&database(&directory), Silent);
        assert_eq!(silent.view(now).today, "Today: 2 min");
        assert_eq!(silent.today(now).expect("today").total_seconds, 123);
    }

    #[test]
    fn today_is_empty_before_the_first_input_and_an_error_when_not_recording() {
        let directory = TempDir::new().expect("directory");
        let quiet = start(&database(&directory), Refusing);
        // The collector did not start, so the database was released: no recorder.
        assert_eq!(
            quiet.today(instant("2026-03-02T09:02:00Z")),
            Err("Not recording: collection did not start".to_owned())
        );

        let directory = TempDir::new().expect("directory");
        let recording = start(&database(&directory), Silent);
        assert_eq!(
            recording.today(instant("2026-03-02T09:02:00Z")),
            Ok(TodayView::empty())
        );
    }

    #[test]
    fn missing_accessibility_is_said_and_recording_goes_on() {
        let directory = TempDir::new().expect("directory");
        let mut collector = Live::default();
        collector.denied = true;
        let recording = start(&database(&directory), collector);
        let view = recording.view(instant("2026-03-02T09:02:00Z"));
        assert_eq!(view.today, "Today: 2 min");
        assert_eq!(view.notices(), [ACCESSIBILITY_NEEDED]);
        assert_eq!(view.trouble, None);
    }

    #[test]
    fn a_second_instance_does_not_record() {
        let directory = TempDir::new().expect("directory");
        let _first = start(&database(&directory), Live::default());
        let second = start(&database(&directory), Live::default());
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
                private_unknown: Vec::new(),
            }
        }
    }

    #[test]
    fn a_collector_that_does_not_start_releases_the_database() {
        let directory = TempDir::new().expect("directory");
        let failed = start(&database(&directory), Refusing);
        assert_eq!(
            failed
                .view(instant("2026-03-02T09:02:00Z"))
                .trouble
                .as_deref(),
            Some("Not recording: collection did not start")
        );
        let next = start(&database(&directory), Live::default());
        let view = next.view(instant("2026-03-02T09:02:00Z"));
        assert_eq!(view.trouble, None);
        assert_eq!(view.today, "Today: 2 min");
    }

    #[test]
    fn a_newer_database_is_left_alone() {
        let directory = TempDir::new().expect("directory");
        let path = database(&directory);
        start(&path, Live::default()).stop();
        // `user_version`, the schema version, is at byte 60 of an SQLite file.
        let mut bytes = fs::read(&path).expect("database");
        bytes[60..64].copy_from_slice(&1000_u32.to_be_bytes());
        fs::write(&path, &bytes).expect("write");

        let recording = start(&path, Live::default());
        assert_eq!(
            recording
                .view(instant("2026-03-02T09:02:00Z"))
                .trouble
                .as_deref(),
            Some("Not recording: the database is from a newer Horarium")
        );
        assert_eq!(fs::read(&path).expect("database"), bytes);
    }

    /// The app leaves what a browser window says to the collector: it records
    /// the title of a window that the collector reports as not private.
    #[test]
    fn a_browser_window_reaches_the_recorder_as_the_collector_sent_it() {
        let directory = TempDir::new().expect("directory");
        let mut recording = start(&database(&directory), Live::default());
        let windows = [
            (130, "com.google.Chrome", "Synthetic page", false),
            (140, "com.google.Chrome", "Synthetic private page", true),
            (150, "com.example.editor", "Synthetic file", false),
        ];
        for (second, bundle_id, title, private) in windows {
            let Input::Snapshot(mut snapshot) = input(second) else {
                unreachable!("a snapshot");
            };
            snapshot.app.bundle_id = bundle_id.to_owned();
            snapshot.window_title = Some(title.to_owned());
            snapshot.private = private;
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
        let titles: Vec<&str> = rows
            .iter()
            .filter_map(|row| row.window_title.as_deref())
            .collect();
        assert!(titles.contains(&"Synthetic page"), "{titles:?}");
        assert!(!titles.contains(&"Synthetic private page"), "{titles:?}");
    }

    #[test]
    fn the_status_file_is_written_by_the_recording_instance_only() {
        let directory = TempDir::new().expect("directory");
        let path = directory.path().join("Horarium/horarium.db.status.json");
        let mut first = start(&database(&directory), Live::default());
        first.report(instant("2026-03-02T09:02:00Z"));
        let written = fs::read_to_string(&path).expect("status file");
        let status = StatusFile::read(&path).expect("readable").expect("a file");
        assert_eq!(
            status,
            StatusFile {
                version: STATUS_FILE_VERSION,
                written_at: instant("2026-03-02T09:02:00Z"),
                pid: std::process::id(),
                app_version: env!("CARGO_PKG_VERSION").to_owned(),
                state: RecordingState::Recording,
                accessibility: Access::Granted,
                automation: Vec::new(),
                records_private: Vec::new(),
                ax_field: Vec::new(),
                settings_problems: Vec::new(),
            }
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&path).expect("metadata").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        let mut second = start(&database(&directory), Live::default());
        second.report(instant("2026-03-02T09:03:00Z"));
        second.stop();
        assert_eq!(fs::read_to_string(&path).expect("status file"), written);

        first.stop();
        assert!(!path.exists());
    }

    #[test]
    fn the_status_file_carries_the_automation_the_collector_reports() {
        let directory = TempDir::new().expect("directory");
        let browser = |bundle_id: &str, state| BrowserAutomation {
            bundle_id: bundle_id.to_owned(),
            state,
        };
        let mut collector = Live::default();
        collector.denied = true;
        collector.automation = vec![
            browser("com.google.Chrome", Automation::Granted),
            browser("com.brave.Browser", Automation::Denied),
            browser("com.apple.Safari", Automation::NotDetermined),
            browser("org.chromium.Chromium", Automation::Unknown),
            browser("com.microsoft.edgemac", Automation::NotInstalled),
        ];
        let recording = start(&database(&directory), collector);
        let now = instant("2026-03-02T09:02:00Z");
        recording.report(now);

        let path = horarium_commands::status_file_path(&database(&directory));
        let status = StatusFile::read(&path).expect("readable").expect("a file");
        assert_eq!(status.accessibility, Access::Denied);
        let entry = |browser: &str, access| BrowserAccess {
            browser: browser.to_owned(),
            access,
            checked_at: now,
        };
        assert_eq!(
            status.automation,
            [
                entry("com.google.Chrome", Access::Granted),
                entry("com.brave.Browser", Access::Denied),
                entry("com.apple.Safari", Access::Unknown),
                entry("org.chromium.Chromium", Access::Unknown),
            ]
        );
    }

    #[test]
    fn the_status_file_names_the_browsers_recorded_although_private_is_unknown() {
        let directory = TempDir::new().expect("directory");
        let candidate = |bundle_id: &str, recorded| PrivateUnknownBrowser {
            bundle_id: bundle_id.to_owned(),
            reason: PrivateUnknownReason::NoSignal,
            recorded,
        };
        let mut collector = Live::default();
        collector.private_unknown = vec![
            candidate("com.apple.Safari", true),
            candidate("org.mozilla.firefox", false),
            candidate("app.zen-browser.zen", true),
        ];
        // Closed, so nothing of it is recorded now.
        collector.private_unknown.push(PrivateUnknownBrowser {
            bundle_id: "com.brave.Browser".to_owned(),
            reason: PrivateUnknownReason::AutomationUnknown,
            recorded: true,
        });
        let recording = start(&database(&directory), collector);
        recording.report(instant("2026-03-02T09:02:00Z"));

        let path = horarium_commands::status_file_path(&database(&directory));
        let status = StatusFile::read(&path).expect("readable").expect("a file");
        assert_eq!(
            status.records_private,
            ["com.apple.Safari", "app.zen-browser.zen"]
        );
    }

    #[test]
    fn a_collector_that_needs_no_accessibility_does_not_report_it_granted() {
        let report = PermissionReport {
            accessibility: Permission::NotRequired,
            automation: Vec::new(),
            private_unknown: Vec::new(),
        };
        let file = status_file(
            &report,
            &MethodReport::default(),
            instant("2026-03-02T09:02:00Z"),
        );
        assert_eq!(file.accessibility, Access::Unknown);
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

        let mut recording = start(&link, Live::default());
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

    #[cfg(unix)]
    fn user_exclusions(directory: &TempDir, mode: u32, text: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let path = horarium_commands::exclusions_file_path(&database(directory));
        fs::create_dir_all(path.parent().expect("parent")).expect("directory");
        fs::write(&path, text).expect("write");
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("mode");
        path
    }

    #[cfg(unix)]
    #[test]
    fn an_app_in_the_users_file_is_not_recorded() {
        let now = instant("2026-03-02T09:02:00Z");
        let directory = TempDir::new().expect("directory");
        user_exclusions(&directory, 0o600, "bundle_ids:\n  - com.example.editor\n");
        let recording = start(&database(&directory), Live::default());
        let view = recording.view(now);
        assert_eq!(view.today, "Today: 0 min");
        assert_eq!(view.trouble, None);

        // The same stream with no file is recorded.
        let directory = TempDir::new().expect("directory");
        let recording = start(&database(&directory), Live::default());
        assert_eq!(recording.view(now).today, "Today: 2 min");
    }

    #[cfg(unix)]
    #[test]
    fn a_site_in_the_users_file_is_not_recorded() {
        let directory = TempDir::new().expect("directory");
        user_exclusions(&directory, 0o600, "hosts:\n  - example.org\n");
        let mut recording = start(&database(&directory), Live::default());
        for (second, title, url) in [
            (
                130,
                "Synthetic excluded page",
                "https://vault.example.org/a",
            ),
            (140, "Synthetic kept page", "https://example.net/b"),
        ] {
            let Input::Snapshot(mut snapshot) = input(second) else {
                unreachable!("a snapshot");
            };
            snapshot.app.bundle_id = "com.google.Chrome".to_owned();
            snapshot.window_title = Some(title.to_owned());
            snapshot.url = Some(url.parse().expect("a URL"));
            record(&recording.shared, Input::Snapshot(snapshot));
        }
        // Closes the span of the last page.
        record(&recording.shared, input(150));
        recording.stop();

        let again = Recorder::open(
            database(&directory),
            CoalescerConfig::default(),
            Catalog::default(),
            Exclusions::built_in(),
        )
        .expect("reopen");
        let rows = again.today(&input_time(150)).expect("today").rows;
        let titles: Vec<&str> = rows
            .iter()
            .filter_map(|row| row.window_title.as_deref())
            .collect();
        assert!(!titles.contains(&"Synthetic excluded page"), "{titles:?}");
        assert!(titles.contains(&"Synthetic kept page"), "{titles:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_used_stops_recording_and_says_why() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        const VALID: &str = "bundle_ids:\n  - com.example.editor\n";
        type Prepare = Box<dyn Fn(&TempDir)>;

        let now = instant("2026-03-02T09:02:00Z");
        let cases: [(&str, Prepare); 4] = [
            (
                "mode 644",
                Box::new(|directory| {
                    user_exclusions(directory, 0o644, VALID);
                }),
            ),
            (
                "invalid YAML",
                Box::new(|directory| {
                    user_exclusions(directory, 0o600, "bundle_ids: [unclosed\n");
                }),
            ),
            (
                "larger than 256 KiB",
                Box::new(|directory| {
                    let text = format!("{VALID}#{}\n", "x".repeat(256 * 1024));
                    user_exclusions(directory, 0o600, &text);
                }),
            ),
            (
                "a link",
                Box::new(|directory| {
                    let target = directory.path().join("elsewhere.yaml");
                    // Mode 600, so that only the link check can refuse it.
                    fs::write(&target, VALID).expect("write");
                    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).expect("mode");
                    let path = horarium_commands::exclusions_file_path(&database(directory));
                    fs::create_dir_all(path.parent().expect("parent")).expect("directory");
                    symlink(&target, &path).expect("link");
                }),
            ),
        ];
        for (name, prepare) in cases {
            let directory = TempDir::new().expect("directory");
            prepare(&directory);
            let recording = start(&database(&directory), Live::default());
            let view = recording.view(now);
            let trouble = view.trouble.as_deref().unwrap_or_default();
            assert!(trouble.starts_with("Not recording: "), "{name}: {trouble}");
            assert!(trouble.contains("exclusion"), "{name}: {trouble}");
            assert_eq!(view.notices(), [trouble], "{name}");
            assert_eq!(view.today, NO_TOTAL, "{name}");
            assert_eq!(recording.today(now), Err(trouble.to_owned()), "{name}");
            // Not even the database was opened.
            assert!(!database(&directory).exists(), "{name}");
        }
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

    #[test]
    fn permissions_are_asked_for_only_by_the_instance_that_records() {
        let directory = TempDir::new().expect("directory");
        let asked = std::cell::Cell::new(0);
        let first = start_asking(&database(&directory), Silent, || asked.set(asked.get() + 1));
        assert_eq!(asked.get(), 1);
        let second = start_asking(&database(&directory), Silent, || asked.set(asked.get() + 1));
        assert_eq!(asked.get(), 1);
        drop((first, second));

        // Asked before the collector subscribes, so that the permission
        // applies from its first sample, even if the subscription then fails.
        let refused = start_asking(&database(&directory), Refusing, || {
            asked.set(asked.get() + 1);
        });
        assert_eq!(asked.get(), 2);
        drop(refused);
    }

    #[test]
    fn a_tick_works_without_the_lock_on_the_recording() {
        let directory = TempDir::new().expect("directory");
        let mut recording = start(&database(&directory), Live::default());
        let tick = recording.tick();
        // The recording is free to stop while the tick is still in use.
        recording.stop();
        let path = horarium_commands::status_file_path(&database(&directory));
        tick.report(instant("2026-03-02T09:02:00Z"));
        assert!(!path.exists(), "a report after the stop leaves no file");
        assert_eq!(tick.view(instant("2026-03-02T09:02:00Z")).today, NO_TOTAL);
    }
}
