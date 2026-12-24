use std::sync::{Arc, Mutex};

use horarium_collector_api::{Coalescer, PresenceState};
use horarium_model::{UtcInstant, Zone};

use super::*;
use crate::AeFailure;

#[derive(Default)]
struct Desk {
    front: Option<FrontApp>,
    /// The collector's own pid. `None` unless a test is that process.
    own_pid: Option<i32>,
    idle: Duration,
    clock: Duration,
}

/// A system whose state the test changes through the shared `Desk`.
#[derive(Clone, Default)]
struct FakeSystem(Arc<Mutex<Desk>>);

impl System for FakeSystem {
    fn frontmost(&mut self) -> Option<FrontApp> {
        self.0.lock().unwrap().front.clone()
    }

    fn own_pid(&mut self) -> Option<i32> {
        self.0.lock().unwrap().own_pid
    }

    fn idle_for(&mut self) -> Duration {
        self.0.lock().unwrap().idle
    }

    fn now(&mut self) -> (Timestamp, MonotonicInstant) {
        let clock = self.0.lock().unwrap().clock;
        (
            Timestamp::new(
                UtcInstant::UNIX_EPOCH + clock,
                Zone::fixed(0).expect("zero is in range"),
            ),
            MonotonicInstant::new(clock),
        )
    }
}

#[derive(Default)]
struct Screen {
    /// Failures returned by the next window requests, first one first.
    window_failures: Vec<AxFailure>,
    window_requests: usize,
    no_window: bool,
    title: String,
    document: Option<String>,
    document_fails: bool,
    /// A document request blocks until this channel closes.
    stall_document: Option<Receiver<()>>,
    /// Which window is focused.
    window: u32,
    /// What Apple Events answer.
    mode: Option<Result<String, AeFailure>>,
    url: Option<Result<String, AeFailure>>,
    /// The name of the front window of Apple Events.
    name: Option<String>,
    /// The address request blocks until this channel closes.
    stall_url: Option<Receiver<()>>,
    /// The title the window gets while the address is asked.
    title_moves_to: Option<String>,
    mode_requests: usize,
    url_requests: usize,
    /// The window that gets the focus while the mode is asked.
    focus_moves_to: Option<u32>,
    /// What the `ax_field` search finds, first one first; the last one repeats.
    found: Vec<Found>,
    field_requests: usize,
    title_requests: usize,
    /// The title the window gets while it is searched.
    title_moves_after_field: Option<String>,
    /// How many title requests are answered before one fails.
    title_fails_after: Option<usize>,
    enable_requests: Vec<i32>,
}

#[derive(Clone, Default)]
struct FakeAccessibility(Arc<Mutex<Screen>>);

impl Accessibility for FakeAccessibility {
    type Window = u32;

    fn focused_window(&mut self, _: i32) -> Result<Option<u32>, AxFailure> {
        let mut screen = self.0.lock().unwrap();
        screen.window_requests += 1;
        if !screen.window_failures.is_empty() {
            return Err(screen.window_failures.remove(0));
        }
        Ok((!screen.no_window).then_some(screen.window))
    }

    fn title(&mut self, _: &u32) -> Result<Option<String>, AxFailure> {
        let mut screen = self.0.lock().unwrap();
        screen.title_requests += 1;
        match screen.title_fails_after {
            Some(0) => {
                screen.title_fails_after = None;
                return Err(AxFailure::CannotComplete);
            }
            Some(left) => screen.title_fails_after = Some(left - 1),
            None => {}
        }
        Ok(Some(screen.title.clone()))
    }

    fn document(&mut self, _: &u32) -> Result<Option<String>, AxFailure> {
        let stall = self.0.lock().unwrap().stall_document.take();
        if let Some(stall) = stall {
            let _ = stall.recv();
        }
        let screen = self.0.lock().unwrap();
        if screen.document_fails {
            return Err(AxFailure::Other);
        }
        Ok(screen.document.clone())
    }

    fn field(&mut self, _: &u32, _: &str, _: FieldSpec) -> Found {
        let mut screen = self.0.lock().unwrap();
        screen.field_requests += 1;
        if let Some(title) = screen.title_moves_after_field.take() {
            screen.title = title;
        }
        if screen.found.len() > 1 {
            screen.found.remove(0)
        } else {
            screen.found.first().cloned().unwrap_or(Found::Absent)
        }
    }

    fn enable_web_content(&mut self, pid: i32) {
        self.0.lock().unwrap().enable_requests.push(pid);
    }
}

impl AppleEvents for FakeAccessibility {
    fn window_mode(&mut self, _: i32) -> Result<String, AeFailure> {
        let mut screen = self.0.lock().unwrap();
        screen.mode_requests += 1;
        if let Some(window) = screen.focus_moves_to.take() {
            screen.window = window;
        }
        screen.mode.clone().unwrap_or(Err(AeFailure::NoAnswer))
    }

    fn window_name(&mut self, _: i32) -> Result<String, AeFailure> {
        let name = self.0.lock().unwrap().name.clone();
        name.ok_or(AeFailure::NoAnswer)
    }

    fn tab_url(&mut self, _: i32, _: bool) -> Result<String, AeFailure> {
        let stall = self.0.lock().unwrap().stall_url.take();
        if let Some(stall) = stall {
            let _ = stall.recv();
        }
        let mut screen = self.0.lock().unwrap();
        screen.url_requests += 1;
        if let Some(title) = screen.title_moves_to.take() {
            screen.title = title;
        }
        screen.url.clone().unwrap_or(Err(AeFailure::NoAnswer))
    }
}

fn app(pid: i32, bundle_id: &str, name: &str) -> FrontApp {
    FrontApp {
        pid,
        app: AppRef {
            bundle_id: bundle_id.into(),
            name: name.into(),
        },
    }
}

fn editor() -> FrontApp {
    app(1, "com.example.editor", "Editor")
}

/// Long enough that a loaded test machine does not hit it by accident.
const TIMING: Timing = Timing {
    tick: Duration::from_secs(1),
    heartbeat: Duration::from_millis(3300),
    limit: Duration::from_secs(5),
    retry_after: Duration::ZERO,
};

struct Bench {
    system: FakeSystem,
    accessibility: FakeAccessibility,
    sampler: Sampler<FakeSystem>,
}

impl Bench {
    fn new(timing: Timing) -> Self {
        let system = FakeSystem::default();
        let accessibility = FakeAccessibility::default();
        system.0.lock().unwrap().front = Some(editor());
        accessibility.0.lock().unwrap().title = "main.rs".into();
        let sampler = Sampler::new(system.clone(), accessibility.clone(), timing).unwrap();
        Self {
            system,
            accessibility,
            sampler,
        }
    }

    /// One second passes, then a sample is taken.
    fn tick(&mut self) -> Option<Input> {
        self.system.0.lock().unwrap().clock += Duration::from_secs(1);
        self.sampler.sample()
    }

    fn snapshot(&mut self) -> Snapshot {
        match self.tick() {
            Some(Input::Snapshot(snapshot)) => *snapshot,
            other => panic!("expected a snapshot, got {other:?}"),
        }
    }
}

#[test]
fn an_application_switch_is_sent_on_the_next_tick() {
    let mut bench = Bench::new(TIMING);
    assert_eq!(bench.snapshot().app, editor().app);
    assert_eq!(bench.tick(), None);
    bench.system.0.lock().unwrap().front = Some(app(2, "com.example.mail", "Mail"));
    assert_eq!(bench.snapshot().app.bundle_id, "com.example.mail");
}

#[test]
fn applications_with_one_bundle_id_are_told_apart_by_name() {
    let mut bench = Bench::new(TIMING);
    bench.system.0.lock().unwrap().front = Some(app(2, "com.example.shell", "One"));
    bench.snapshot();
    bench.system.0.lock().unwrap().front = Some(app(3, "com.example.shell", "Two"));
    assert_eq!(bench.snapshot().app.name, "Two");
}

#[test]
fn a_process_without_a_bundle_id_is_sent_by_name() {
    let mut bench = Bench::new(TIMING);
    bench.system.0.lock().unwrap().front = Some(app(2, "", "update-helper"));
    let snapshot = bench.snapshot();
    assert_eq!(snapshot.app.bundle_id, "");
    assert_eq!(snapshot.app.name, "update-helper");
}

#[test]
fn a_new_title_is_sent() {
    let mut bench = Bench::new(TIMING);
    bench.snapshot();
    bench.accessibility.0.lock().unwrap().title = "lib.rs".into();
    assert_eq!(bench.snapshot().window_title.as_deref(), Some("lib.rs"));
}

#[test]
fn an_unchanged_window_is_sent_again_within_five_seconds() {
    let mut bench = Bench::new(TIMING);
    let sent: Vec<usize> = (0..21).filter(|_| bench.tick().is_some()).collect();
    assert_eq!(sent, [0, 4, 8, 12, 16, 20]);
}

#[test]
fn a_return_after_a_pause_is_sent_at_once() {
    let mut bench = Bench::new(TIMING);
    bench.snapshot();
    bench.system.0.lock().unwrap().idle = Duration::from_mins(5);
    bench.tick();
    bench.system.0.lock().unwrap().idle = Duration::from_millis(200);
    assert_eq!(bench.snapshot().idle_for, Duration::from_millis(200));
}

#[test]
fn an_application_without_a_window_has_no_title() {
    let mut bench = Bench::new(TIMING);
    bench.accessibility.0.lock().unwrap().no_window = true;
    let snapshot = bench.snapshot();
    assert_eq!(snapshot.window_title, None);
    assert_eq!(snapshot.document, None);
    assert_eq!(snapshot.state, ReportedState::Active);
}

#[test]
fn a_field_that_times_out_is_missing_and_the_loop_goes_on() {
    let mut bench = Bench::new(Timing {
        // Time enough for the title on a loaded machine.
        limit: Duration::from_secs(2),
        ..TIMING
    });
    let (release, stall) = mpsc::channel::<()>();
    {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.stall_document = Some(stall);
        screen.document = Some("file:///tmp/a.txt".into());
    }
    let first = bench.snapshot();
    assert_eq!(first.window_title.as_deref(), Some("main.rs"));
    assert_eq!(first.document, None);

    // While the request hangs, another application is still followed.
    bench.system.0.lock().unwrap().front = Some(app(2, "com.example.mail", "Mail"));
    let second = bench.snapshot();
    assert_eq!(second.app.name, "Mail");
    assert_eq!(second.window_title, None);

    drop(release);
    let recovered = (0..100)
        .find_map(|_| {
            thread::sleep(Duration::from_millis(10));
            match bench.tick() {
                Some(Input::Snapshot(snapshot)) => snapshot.document,
                _ => None,
            }
        })
        .expect("the document comes back");
    assert_eq!(recovered, PathBuf::from("/tmp/a.txt"));
}

#[test]
fn cannot_complete_after_a_switch_is_retried_once() {
    let mut bench = Bench::new(TIMING);
    bench.accessibility.0.lock().unwrap().window_failures = vec![AxFailure::CannotComplete];
    assert_eq!(bench.snapshot().window_title.as_deref(), Some("main.rs"));
    assert_eq!(bench.accessibility.0.lock().unwrap().window_requests, 2);

    bench.system.0.lock().unwrap().front = Some(app(2, "com.example.mail", "Mail"));
    bench.accessibility.0.lock().unwrap().window_failures = vec![AxFailure::CannotComplete; 2];
    assert_eq!(bench.snapshot().window_title, None);
    assert_eq!(bench.accessibility.0.lock().unwrap().window_requests, 4);
}

#[test]
fn other_failures_and_later_samples_are_not_retried() {
    let mut bench = Bench::new(TIMING);
    bench.accessibility.0.lock().unwrap().window_failures = vec![AxFailure::Other];
    assert_eq!(bench.snapshot().window_title, None);
    bench.accessibility.0.lock().unwrap().window_failures = vec![AxFailure::CannotComplete];
    bench.tick();
    assert_eq!(bench.accessibility.0.lock().unwrap().window_requests, 2);
}

/// The collector's own pid in `our_own_process_is_one_gap`.
const OUR_PID: i32 = 4_242;

#[test]
fn our_own_process_is_one_gap() {
    let mut bench = Bench::new(TIMING);
    bench.snapshot();
    let requests = bench.accessibility.0.lock().unwrap().window_requests;
    // Only this test sets `own_pid` (the fake's default is `None`), so the
    // pid must differ only from the other processes below: `editor()` (1)
    // and the namesake (8).
    let pid = OUR_PID;
    bench.system.0.lock().unwrap().own_pid = Some(pid);
    bench.system.0.lock().unwrap().front = Some(app(pid, "io.github.horarium", "horarium-desktop"));
    assert!(matches!(bench.tick(), Some(Input::Gap { .. })));
    // Its windows are not read, and it is not sampled again.
    assert_eq!(
        bench.accessibility.0.lock().unwrap().window_requests,
        requests
    );
    assert_eq!(bench.tick(), None);
    bench.system.0.lock().unwrap().front = Some(editor());
    assert_eq!(bench.snapshot().app, editor().app);

    // The same name on another process is still the application in front.
    bench.system.0.lock().unwrap().front = Some(app(8, "", "horarium-desktop"));
    assert_eq!(bench.snapshot().app.name, "horarium-desktop");

    bench.system.0.lock().unwrap().front = Some(app(pid, "io.github.horarium", "Horarium"));
    assert!(matches!(bench.tick(), Some(Input::Gap { .. })));
    assert_eq!(bench.sampler.stop(), None);
}

#[test]
fn no_frontmost_application_is_one_gap() {
    let mut bench = Bench::new(TIMING);
    bench.snapshot();
    bench.system.0.lock().unwrap().front = None;
    assert!(matches!(bench.tick(), Some(Input::Gap { .. })));
    assert_eq!(bench.tick(), None);
    assert_eq!(bench.sampler.stop(), None);
    bench.system.0.lock().unwrap().front = Some(editor());
    bench.snapshot();
}

#[test]
fn the_loop_samples_on_a_wake_and_closes_with_a_gap() {
    let system = FakeSystem::default();
    system.0.lock().unwrap().front = Some(editor());
    let sampler = Sampler::new(
        system.clone(),
        FakeAccessibility::default(),
        // No tick comes during the test: only the wake can sample again.
        Timing {
            tick: Duration::from_hours(1),
            ..TIMING
        },
    )
    .unwrap();
    let (sink, inputs) = mpsc::channel();
    let running = SamplingLoop::spawn(
        sampler,
        Box::new(move |input| sink.send(input).expect("the test is listening")),
    )
    .unwrap();
    let next = || inputs.recv_timeout(Duration::from_secs(10)).unwrap();

    assert!(matches!(next(), Input::Snapshot(_)));
    system.0.lock().unwrap().front = Some(app(2, "com.example.mail", "Mail"));
    running.waker().wake();
    assert!(matches!(next(), Input::Snapshot(s) if s.app.name == "Mail"));
    drop(running);
    assert!(matches!(next(), Input::Gap { .. }));
}

#[test]
fn the_default_limit_covers_the_retry_and_keeps_inputs_5_s_apart() {
    let timing = Timing::default();
    // A switch: a request that times out, the pause, and three more requests
    // that each wait the whole Accessibility timeout.
    assert!(timing.limit >= timing.retry_after + AX_TIMEOUT * 4);
    // A heartbeat found due up to one interval between samples late (a tick,
    // or a slow sample), then a sample that takes the whole limit.
    let interval = timing.tick.max(timing.limit);
    assert!(timing.heartbeat + interval + timing.limit < Duration::from_secs(5));
}

#[test]
fn direction_marks_are_removed_from_titles() {
    assert_eq!(
        window_title("\u{200e}\u{2068}Team chat\u{2069} – (3)\u{200f}").as_deref(),
        Some("Team chat – (3)")
    );
    assert_eq!(window_title("a\u{202e}b").as_deref(), Some("ab"));
    // A zero-width joiner holds an emoji together.
    assert_eq!(
        window_title("\u{1f469}\u{200d}\u{1f4bb}").as_deref(),
        Some("\u{1f469}\u{200d}\u{1f4bb}")
    );
    assert_eq!(window_title("\u{200e}"), None);
}

#[test]
fn only_files_are_documents() {
    let file = |path: &str| Some(PathBuf::from(path));
    assert_eq!(
        document_file("file:///Users/a/My%20Notes.txt"),
        file("/Users/a/My Notes.txt")
    );
    assert_eq!(
        document_file("file://mac.example/Users/a/src/"),
        file("/Users/a/src/")
    );
    assert_eq!(document_file("/tmp/x"), file("/tmp/x"));
    assert_eq!(document_file("https://example.com/p?q=1"), None);
    assert_eq!(document_file("about:blank"), None);
    assert_eq!(document_file("Untitled"), None);
}

const PAGE: &str = "https://user:pw@bank.example/a?token=1#top";

/// A bench with a browser in front, whose window is titled "Accounts".
fn browsing(bundle_id: &str) -> Bench {
    let bench = Bench::new(TIMING);
    bench.system.0.lock().unwrap().front = Some(app(2, bundle_id, "Browser"));
    {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.title = "Accounts".into();
        screen.name = Some("Accounts".into());
    }
    bench
}

fn chrome() -> Bench {
    let bench = browsing("com.google.Chrome");
    {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.mode = Some(Ok("normal".into()));
        screen.url = Some(Ok(PAGE.into()));
    }
    bench
}

/// The same bench, set to record windows that may be private.
fn recording(mut bench: Bench) -> Bench {
    bench.sampler = bench.sampler.with_unknown_private(UnknownPrivate::Record);
    bench
}

fn url(snapshot: &Snapshot) -> Option<&str> {
    snapshot.url.as_ref().map(Url::as_str)
}

#[test]
fn the_tab_address_is_passed_on_as_read() {
    for bundle_id in ["com.google.Chrome", "com.apple.Safari"] {
        let mut bench = browsing(bundle_id);
        if bundle_id == "com.apple.Safari" {
            bench = recording(bench);
        }
        {
            let mut screen = bench.accessibility.0.lock().unwrap();
            screen.mode = Some(Ok("normal".into()));
            screen.url = Some(Ok(PAGE.into()));
        }
        let snapshot = bench.snapshot();
        assert_eq!(url(&snapshot), Some(PAGE), "{bundle_id}");
        assert_eq!(snapshot.window_title.as_deref(), Some("Accounts"));
        assert!(!snapshot.private);
    }
}

#[test]
fn chromium_takes_the_address_from_the_document_and_remembers_the_window() {
    let mut bench = chrome();
    bench.accessibility.0.lock().unwrap().document = Some(PAGE.into());
    assert_eq!(url(&bench.snapshot()), Some(PAGE));
    bench.accessibility.0.lock().unwrap().mode = Some(Err(AeFailure::NoAnswer));
    for _ in 0..4 {
        bench.tick();
    }
    let screen = bench.accessibility.0.lock().unwrap();
    assert_eq!((screen.mode_requests, screen.url_requests), (1, 1));
}

#[test]
fn a_navigation_is_sent_at_once() {
    let mut bench = chrome();
    bench.snapshot();
    bench.accessibility.0.lock().unwrap().url = Some(Ok("https://bank.example/b".into()));
    assert_eq!(url(&bench.snapshot()), Some("https://bank.example/b"));
}

#[test]
fn no_answer_for_an_unknown_window_records_the_application_only() {
    let mut bench = chrome();
    {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.mode = Some(Err(AeFailure::NoAnswer));
        screen.document = Some(PAGE.into());
    }
    let snapshot = bench.snapshot();
    assert_eq!(snapshot.app.name, "Browser");
    assert_eq!(
        (url(&snapshot), snapshot.window_title.as_deref()),
        (None, None)
    );
    assert!(!snapshot.private);
    // The failure is not remembered.
    bench.accessibility.0.lock().unwrap().mode = Some(Ok("normal".into()));
    assert_eq!(url(&bench.snapshot()), Some(PAGE));
}

/// The snapshot says which application is in front and nothing about it.
fn assert_application_only(snapshot: &Snapshot) {
    assert_eq!(snapshot.app.name, "Browser");
    assert_eq!(snapshot.window_title, None);
    assert_eq!(snapshot.document, None);
    assert_eq!(url(snapshot), None);
    assert!(!snapshot.private);
}

fn declined() -> Bench {
    let bench = chrome();
    {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.mode = Some(Err(AeFailure::NotPermitted));
        screen.document = Some(PAGE.into());
    }
    bench
}

#[test]
fn a_declined_automation_records_the_application_only() {
    assert_application_only(&declined().snapshot());
}

#[test]
fn a_declined_automation_keeps_the_title_when_recording_is_on() {
    let snapshot = recording(declined()).snapshot();
    // The filter needs the address to exclude a site.
    assert_eq!(url(&snapshot), Some(PAGE));
    assert_eq!(snapshot.window_title.as_deref(), Some("Accounts"));
    assert!(!snapshot.private);
}

#[test]
fn a_window_that_told_it_is_normal_stays_shown_after_a_decline() {
    let mut bench = chrome();
    bench.accessibility.0.lock().unwrap().document = Some(PAGE.into());
    bench.snapshot();
    {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.mode = Some(Err(AeFailure::NotPermitted));
        screen.document = None;
    }
    let snapshot = bench.snapshot();
    assert_eq!(url(&snapshot), None);
    assert_eq!(snapshot.window_title.as_deref(), Some("Accounts"));
}

#[test]
fn safari_and_firefox_record_the_application_only() {
    let firefox_family = [
        "org.mozilla.firefox",
        "org.mozilla.firefoxdeveloperedition",
        "org.mozilla.nightly",
        "app.zen-browser.zen",
    ];
    let safari = ["com.apple.Safari", "com.apple.SafariTechnologyPreview"];
    for bundle_id in firefox_family.into_iter().chain(safari) {
        let mut bench = browsing(bundle_id);
        {
            let mut screen = bench.accessibility.0.lock().unwrap();
            screen.document = Some("file:///tmp/a.txt".into());
            screen.url = Some(Ok(PAGE.into()));
        }
        assert_application_only(&bench.snapshot());
        assert_eq!(bench.accessibility.0.lock().unwrap().url_requests, 0);
    }
}

#[test]
fn safari_and_firefox_keep_the_title_when_recording_is_on() {
    for bundle_id in [
        "com.apple.Safari",
        "org.mozilla.firefox",
        "app.zen-browser.zen",
    ] {
        let mut bench = recording(browsing(bundle_id));
        // Safari with Automation declined; Firefox is not asked.
        bench.accessibility.0.lock().unwrap().url = Some(Err(AeFailure::NotPermitted));
        let snapshot = bench.snapshot();
        assert_eq!(url(&snapshot), None);
        assert_eq!(
            snapshot.window_title.as_deref(),
            Some("Accounts"),
            "{bundle_id}"
        );
    }
}

/// The same bench, set to record the browsers in `bundle_ids` only.
fn recording_only(mut bench: Bench, bundle_ids: &[&str]) -> Bench {
    bench.sampler = bench
        .sampler
        .with_unknown_private(UnknownPrivatePolicy::record_for(bundle_ids.iter().copied()));
    bench
}

#[test]
fn an_opt_in_covers_the_named_browser_only() {
    let opted_in = ["com.apple.Safari", "com.google.Chrome"];
    for bundle_id in [
        "com.apple.Safari",
        "org.mozilla.firefox",
        "com.apple.SafariTechnologyPreview",
    ] {
        let mut bench = recording_only(browsing(bundle_id), &opted_in);
        bench.accessibility.0.lock().unwrap().url = Some(Err(AeFailure::NotPermitted));
        let snapshot = bench.snapshot();
        if bundle_id == "com.apple.Safari" {
            assert_eq!(snapshot.window_title.as_deref(), Some("Accounts"));
        } else {
            assert_application_only(&snapshot);
            assert_eq!(bench.accessibility.0.lock().unwrap().url_requests, 0);
        }
    }
    // Chrome with Automation declined is covered by its own entry, and a
    // Chromium browser that is not named stays withheld.
    let mut named = recording_only(declined(), &opted_in);
    assert_eq!(named.snapshot().window_title.as_deref(), Some("Accounts"));
    let other = recording_only(declined(), &["com.apple.Safari"]);
    assert_application_only(&{ other }.snapshot());
}

#[test]
fn a_change_of_the_policy_applies_at_once_in_both_directions() {
    let handle = PolicyHandle::new(UnknownPrivatePolicy::record_for(["com.apple.Safari"]));
    let mut bench = browsing("com.apple.Safari");
    bench.sampler = bench.sampler.with_policy_handle(handle.clone());
    bench.accessibility.0.lock().unwrap().url = Some(Err(AeFailure::NotPermitted));
    assert_eq!(bench.snapshot().window_title.as_deref(), Some("Accounts"));

    // Opted out: the very next sample says nothing of the window.
    handle.set(UnknownPrivatePolicy::withhold());
    bench.system.0.lock().unwrap().clock += Duration::from_secs(10);
    assert_application_only(&bench.snapshot());

    handle.set(UnknownPrivatePolicy::record_for(["com.apple.Safari"]));
    bench.system.0.lock().unwrap().clock += Duration::from_secs(10);
    assert_eq!(bench.snapshot().window_title.as_deref(), Some("Accounts"));
}

#[test]
fn an_uniform_policy_still_covers_every_browser() {
    let policy = UnknownPrivatePolicy::from(UnknownPrivate::Record);
    assert_eq!(
        policy.for_browser("org.mozilla.firefox"),
        UnknownPrivate::Record
    );
    assert_eq!(
        UnknownPrivatePolicy::default().for_browser("com.apple.Safari"),
        UnknownPrivate::Withhold
    );
}

#[test]
fn an_incognito_window_is_private_and_carries_nothing() {
    let mut bench = chrome();
    bench.snapshot();
    {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.window = 1;
        screen.mode = Some(Ok("incognito".into()));
        screen.document = Some(PAGE.into());
    }
    // The title is that of the previous window: the switch is still sent.
    let snapshot = bench.snapshot();
    assert!(snapshot.private);
    assert_eq!(
        (url(&snapshot), snapshot.window_title.as_deref()),
        (None, None)
    );
    // Remembered, so a browser that stops answering changes nothing.
    bench.accessibility.0.lock().unwrap().mode = Some(Err(AeFailure::NoAnswer));
    for _ in 0..3 {
        if let Some(Input::Snapshot(snapshot)) = bench.tick() {
            assert!(snapshot.private);
        }
    }
    assert_eq!(bench.accessibility.0.lock().unwrap().mode_requests, 2);
}

#[test]
fn an_incognito_title_marks_a_window_private_when_automation_is_declined() {
    for suffix in [
        "Google Chrome (Incognito)",
        "Microsoft Edge (InPrivate)",
        "Brave (Private)",
    ] {
        // Both policies: the marker wins over `Record`.
        for mut bench in [chrome(), recording(chrome())] {
            {
                let mut screen = bench.accessibility.0.lock().unwrap();
                screen.mode = Some(Err(AeFailure::NotPermitted));
                screen.document = Some(PAGE.into());
                screen.title = format!("Bank - {suffix}");
            }
            let snapshot = bench.snapshot();
            assert!(snapshot.private, "{suffix}");
            assert_eq!(
                (url(&snapshot), snapshot.window_title.as_deref()),
                (None, None)
            );
        }
    }
}

#[test]
fn a_title_without_the_marker_is_not_taken_for_a_normal_window() {
    // Declined, no marker: still undecided, so application only.
    let mut bench = chrome();
    {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.mode = Some(Err(AeFailure::NotPermitted));
        screen.document = Some(PAGE.into());
    }
    let snapshot = bench.snapshot();
    assert!(!snapshot.private);
    assert_application_only(&snapshot);

    // The marker is not consulted when the browser answers: its `mode` wins.
    let mut bench = chrome();
    bench.accessibility.0.lock().unwrap().title = "About (Incognito) mode".into();
    let snapshot = bench.snapshot();
    assert!(!snapshot.private);
    assert!(url(&snapshot).is_some());
}

#[test]
fn an_incognito_title_marks_a_window_private_even_without_a_document() {
    let mut bench = recording(chrome());
    {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.mode = Some(Err(AeFailure::NotPermitted));
        screen.document_fails = true;
        screen.title = "Bank (Incognito)".into();
    }
    assert!(bench.snapshot().private);
}

#[test]
fn a_window_remembered_as_normal_is_not_made_private_by_its_title() {
    let mut bench = chrome();
    bench.accessibility.0.lock().unwrap().document = Some(PAGE.into());
    assert!(!bench.snapshot().private);
    {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.mode = Some(Err(AeFailure::NotPermitted));
        screen.document = Some("chrome://newtab/".into());
        screen.title = "About (Incognito) mode".into();
    }
    let snapshot = bench.snapshot();
    assert!(!snapshot.private);
    assert_eq!(
        snapshot.window_title.as_deref(),
        Some("About (Incognito) mode")
    );
}

#[test]
fn a_window_remembered_as_private_stays_private_after_a_decline() {
    for title in ["Bank", "Bank (Incognito)"] {
        let mut bench = recording(chrome());
        {
            let mut screen = bench.accessibility.0.lock().unwrap();
            screen.mode = Some(Ok("incognito".into()));
            screen.document = Some(PAGE.into());
        }
        assert!(bench.snapshot().private);
        {
            let mut screen = bench.accessibility.0.lock().unwrap();
            screen.mode = Some(Err(AeFailure::NotPermitted));
            screen.title = title.into();
        }
        // Unchanged, so sent again on the heartbeat.
        let mut sent = 0;
        for _ in 0..4 {
            if let Some(Input::Snapshot(snapshot)) = bench.tick() {
                sent += 1;
                assert!(snapshot.private, "{title}");
                assert_eq!(
                    (url(&snapshot), snapshot.window_title.as_deref()),
                    (None, None),
                    "{title}"
                );
            }
        }
        assert!(sent > 0, "{title}");
    }
}

#[test]
fn an_answer_about_another_window_is_not_used() {
    // The focus moves while the browser is asked.
    let mut bench = chrome();
    bench.accessibility.0.lock().unwrap().focus_moves_to = Some(7);
    let snapshot = bench.snapshot();
    assert_eq!(
        (url(&snapshot), snapshot.window_title.as_deref()),
        (None, None)
    );

    // The front window of Apple Events shows another page.
    let mut bench = chrome();
    bench.accessibility.0.lock().unwrap().document = Some("https://other.example/".into());
    let snapshot = bench.snapshot();
    assert_eq!(
        (url(&snapshot), snapshot.window_title.as_deref()),
        (None, None)
    );
}

#[test]
fn other_applications_are_recorded_and_not_asked() {
    let mut bench = Bench::new(TIMING);
    bench.snapshot();
    // A browser that is not in the table is an application like any other.
    bench.system.0.lock().unwrap().front = Some(app(2, "com.example.browser", "Other"));
    assert_eq!(bench.snapshot().window_title.as_deref(), Some("main.rs"));
    let screen = bench.accessibility.0.lock().unwrap();
    assert_eq!((screen.mode_requests, screen.url_requests), (0, 0));
}

#[test]
fn a_normal_window_is_not_remembered_without_a_page_to_compare() {
    // A new tab page: the answer cannot be tied to the focused window.
    let mut bench = chrome();
    bench.accessibility.0.lock().unwrap().document = Some("chrome://newtab/".into());
    bench.snapshot();
    {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.document = Some(PAGE.into());
        screen.mode = Some(Ok("incognito".into()));
    }
    assert!(bench.snapshot().private);
}

#[test]
fn a_failed_document_read_does_not_skip_the_page_comparison() {
    let mut bench = chrome();
    bench.accessibility.0.lock().unwrap().document_fails = true;
    assert_application_only(&bench.snapshot());

    // Also for a window that is remembered as normal: without an address the
    // title of an excluded site would be recorded.
    let mut bench = chrome();
    bench.accessibility.0.lock().unwrap().document = Some(PAGE.into());
    bench.snapshot();
    bench.accessibility.0.lock().unwrap().document_fails = true;
    assert_application_only(&bench.snapshot());
}

#[test]
fn a_recorded_browser_gives_the_filter_the_page_it_shows() {
    // No Apple Events answer: Safari declined, or Firefox.
    for bundle_id in ["com.apple.Safari", "org.mozilla.firefox"] {
        let mut bench = recording(browsing(bundle_id));
        bench.accessibility.0.lock().unwrap().document = Some(PAGE.into());
        assert_eq!(url(&bench.snapshot()), Some(PAGE), "{bundle_id}");
    }
}

#[test]
fn a_failed_document_read_withholds_a_recorded_browser() {
    for bundle_id in ["com.apple.Safari", "org.mozilla.firefox"] {
        let mut bench = recording(browsing(bundle_id));
        bench.accessibility.0.lock().unwrap().document_fails = true;
        assert_application_only(&bench.snapshot());
    }
    let bench = declined();
    bench.accessibility.0.lock().unwrap().document_fails = true;
    assert_application_only(&recording(bench).snapshot());
}

/// A recorded Safari window whose address only Apple Events give.
fn safari() -> Bench {
    let bench = recording(browsing("com.apple.Safari"));
    bench.accessibility.0.lock().unwrap().url = Some(Ok(PAGE.into()));
    bench
}

#[test]
fn a_slow_safari_address_never_leaves_a_title_without_it() {
    let mut bench = safari();
    bench.sampler = Sampler::new(
        bench.system.clone(),
        bench.accessibility.clone(),
        Timing {
            limit: Duration::from_millis(500),
            ..TIMING
        },
    )
    .unwrap()
    .with_unknown_private(UnknownPrivate::Record);
    let (release, stall) = mpsc::channel::<()>();
    bench.accessibility.0.lock().unwrap().stall_url = Some(stall);
    assert_application_only(&bench.snapshot());
    drop(release);
}

#[test]
fn a_safari_address_that_does_not_come_withholds_the_title() {
    let mut bench = safari();
    bench.accessibility.0.lock().unwrap().url = Some(Err(AeFailure::NoAnswer));
    assert_application_only(&bench.snapshot());
}

#[test]
fn a_safari_address_of_another_window_is_not_used() {
    // The front window of Apple Events has another title.
    let mut bench = safari();
    bench.accessibility.0.lock().unwrap().name = Some("News".into());
    assert_application_only(&bench.snapshot());

    // It cannot be asked for its title.
    let mut bench = safari();
    bench.accessibility.0.lock().unwrap().name = None;
    assert_application_only(&bench.snapshot());
}

#[test]
fn safari_takes_the_page_of_the_focused_window_over_apple_events() {
    let mut bench = safari();
    {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.document = Some("https://focused.example/".into());
        screen.name = Some("News".into());
    }
    assert_eq!(url(&bench.snapshot()), Some("https://focused.example/"));
    assert_eq!(bench.accessibility.0.lock().unwrap().url_requests, 0);
}

#[test]
fn a_page_that_changes_while_its_address_is_asked_is_withheld() {
    for mut bench in [chrome(), safari()] {
        bench.accessibility.0.lock().unwrap().title_moves_to = Some("Other".into());
        assert_application_only(&bench.snapshot());
    }
}

#[test]
fn an_apple_events_address_that_is_not_a_web_page_is_never_recorded() {
    for address in [
        "file:///Users/someone/notes.html",
        "chrome://settings/",
        "about:blank",
    ] {
        // Chromium: no web address from either source, so the title goes too.
        let mut bench = chrome();
        bench.accessibility.0.lock().unwrap().url = Some(Ok(address.into()));
        assert_application_only(&bench.snapshot());

        // Safari: a page without a site keeps its title, never the address.
        let mut bench = safari();
        bench.accessibility.0.lock().unwrap().url = Some(Ok(address.into()));
        let snapshot = bench.snapshot();
        assert_eq!(url(&snapshot), None, "{address}");
        assert_eq!(snapshot.window_title.as_deref(), Some("Accounts"));
    }
}

#[test]
fn chromium_without_any_address_records_the_application_only() {
    // No web page in `AXDocument` and no answer about the tab.
    let mut bench = chrome();
    bench.accessibility.0.lock().unwrap().url = Some(Err(AeFailure::NoAnswer));
    assert_application_only(&bench.snapshot());

    // A window known to be normal that stops answering on such a page.
    let mut bench = chrome();
    bench.accessibility.0.lock().unwrap().document = Some(PAGE.into());
    bench.snapshot();
    {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.document = None;
        screen.mode = Some(Err(AeFailure::NoAnswer));
    }
    assert_application_only(&bench.snapshot());
}

impl Bench {
    /// A notification arrives, and the sample that follows it is taken.
    fn notify(&mut self, event: SessionEvent) -> Option<Input> {
        self.sampler.session_event(event);
        self.tick()
    }

    fn after(&mut self, event: SessionEvent) -> Snapshot {
        match self.notify(event) {
            Some(Input::Snapshot(snapshot)) => *snapshot,
            other => panic!("expected a snapshot after {event:?}, got {other:?}"),
        }
    }
}

#[track_caller]
fn assert_nothing_about_the_screen(snapshot: &Snapshot, state: ReportedState) {
    assert_eq!(snapshot.state, state);
    assert_eq!(snapshot.app.bundle_id, "");
    assert_eq!(snapshot.app.name, "");
    assert_eq!(snapshot.window_title, None);
    assert_eq!(snapshot.document, None);
    assert_eq!(snapshot.url, None);
    assert_eq!(snapshot.method_field, None);
}

#[test]
fn a_lock_is_reported_without_the_screen_until_the_unlock() {
    let mut bench = Bench::new(TIMING);
    bench.snapshot();
    let requests = bench.accessibility.0.lock().unwrap().window_requests;

    let locked = bench.after(SessionEvent::ScreenLocked);
    assert_nothing_about_the_screen(&locked, ReportedState::Locked);
    // A heartbeat, and no look at the screen in between.
    let heartbeats = (0..8).filter_map(|_| bench.tick()).count();
    assert_eq!(heartbeats, 2);
    assert_eq!(
        bench.accessibility.0.lock().unwrap().window_requests,
        requests
    );

    let back = bench.after(SessionEvent::ScreenUnlocked);
    assert_eq!(back.state, ReportedState::Active);
    assert_eq!(back.app, editor().app);
    assert_eq!(back.window_title.as_deref(), Some("main.rs"));
}

#[test]
fn a_locked_mac_sleeps_and_wakes_still_locked() {
    let mut bench = Bench::new(TIMING);
    bench.snapshot();
    bench.after(SessionEvent::ScreenLocked);
    let asleep = bench.after(SessionEvent::WillSleep);
    assert_nothing_about_the_screen(&asleep, ReportedState::Asleep);

    bench.system.0.lock().unwrap().clock += Duration::from_mins(10);
    let woke = bench.after(SessionEvent::DidWake);
    assert_nothing_about_the_screen(&woke, ReportedState::Locked);
    assert_eq!(
        woke.mono.checked_duration_since(asleep.mono),
        Some(Duration::from_secs(601))
    );
    assert_eq!(
        bench.after(SessionEvent::ScreenUnlocked).state,
        ReportedState::Active
    );
}

#[test]
fn a_wake_without_a_lock_is_active_at_once() {
    let mut bench = Bench::new(TIMING);
    bench.snapshot();
    bench.after(SessionEvent::WillSleep);
    assert_eq!(
        bench.after(SessionEvent::DidWake).state,
        ReportedState::Active
    );
}

#[test]
fn a_user_switch_away_and_back() {
    let mut bench = Bench::new(TIMING);
    bench.snapshot();
    let away = bench.after(SessionEvent::Resigned);
    assert_nothing_about_the_screen(&away, ReportedState::Locked);
    // The lock of the switch gets no unlock of its own.
    assert_eq!(bench.notify(SessionEvent::ScreenLocked), None);
    let back = bench.after(SessionEvent::BecameActive);
    assert_eq!(back.state, ReportedState::Active);
    assert_eq!(back.window_title.as_deref(), Some("main.rs"));
}

#[test]
fn an_unlock_ends_a_sleep_whose_wake_was_not_reported() {
    let mut bench = Bench::new(TIMING);
    bench.snapshot();
    bench.after(SessionEvent::WillSleep);
    assert_eq!(
        bench.after(SessionEvent::ScreenUnlocked).state,
        ReportedState::Active
    );
}

#[test]
fn the_first_request_after_a_lock_is_retried() {
    let mut bench = Bench::new(TIMING);
    bench.snapshot();
    bench.after(SessionEvent::ScreenLocked);
    bench.accessibility.0.lock().unwrap().window_failures = vec![AxFailure::CannotComplete];
    let back = bench.after(SessionEvent::ScreenUnlocked);
    assert_eq!(back.window_title.as_deref(), Some("main.rs"));
}

#[test]
fn stopping_while_locked_closes_with_a_gap() {
    let mut bench = Bench::new(TIMING);
    bench.snapshot();
    bench.after(SessionEvent::ScreenLocked);
    assert!(matches!(bench.sampler.stop(), Some(Input::Gap { .. })));
}

#[test]
fn the_spans_of_a_lock_and_a_sleep_end_where_the_events_were() {
    let mut bench = Bench::new(TIMING);
    let mut coalescer = Coalescer::default();
    let mut spans = Vec::new();
    let steps = [
        (0, None),
        (10, Some(SessionEvent::ScreenLocked)),
        (300, Some(SessionEvent::WillSleep)),
        (600, Some(SessionEvent::DidWake)),
        (20, Some(SessionEvent::ScreenUnlocked)),
        (10, None),
    ];
    for (seconds, event) in steps {
        // `tick` adds the last second.
        bench.system.0.lock().unwrap().clock +=
            Duration::from_secs(seconds).saturating_sub(Duration::from_secs(1));
        if let Some(event) = event {
            bench.sampler.session_event(event);
        }
        // The samples between two events are left out: while active they are
        // closer than this test needs.
        if let Some(input) = bench.tick() {
            spans.extend(coalescer.push(input));
        }
    }
    spans.extend(coalescer.finish());

    let spans: Vec<(i64, i64, PresenceState, bool)> = spans
        .iter()
        .map(|raw| {
            (
                raw.span.start().instant().as_second(),
                raw.span.end().as_second(),
                raw.state,
                raw.content.is_some(),
            )
        })
        .collect();
    assert_eq!(
        spans,
        [
            (1, 11, PresenceState::Active, true),
            (11, 311, PresenceState::Locked, false),
            (311, 911, PresenceState::Asleep, false),
            (911, 931, PresenceState::Locked, false),
            (931, 941, PresenceState::Active, true),
        ]
    );
}

#[test]
fn the_report_of_a_sleep_returns_once_the_sink_has_the_asleep_input() {
    let system = FakeSystem::default();
    system.0.lock().unwrap().front = Some(editor());
    let sampler = Sampler::new(
        system.clone(),
        FakeAccessibility::default(),
        Timing {
            tick: Duration::from_hours(1),
            ..TIMING
        },
    )
    .unwrap();
    let states = Arc::new(Mutex::new(Vec::new()));
    let seen = states.clone();
    let running = SamplingLoop::spawn(
        sampler,
        Box::new(move |input| {
            if let Input::Snapshot(snapshot) = input {
                // A slow sink, so that a report that did not wait would show.
                thread::sleep(Duration::from_millis(50));
                seen.lock().unwrap().push(snapshot.state);
            }
        }),
    )
    .unwrap();
    let waker = running.waker();

    waker.report(SessionEvent::WillSleep);
    assert_eq!(
        *states.lock().unwrap(),
        [ReportedState::Active, ReportedState::Asleep]
    );

    drop(running);
    // The loop has stopped: nothing to wait for.
    let started = Instant::now();
    waker.report(SessionEvent::WillSleep);
    assert!(started.elapsed() < SLEEP_LIMIT);
}

fn ax_fields() -> HashMap<String, FieldSpec> {
    HashMap::from([(
        "com.example.editor".to_owned(),
        FieldSpec {
            ancestor_levels: 3,
            band: 150,
            max_gap: 16,
        },
    )])
}

fn searching(found: Vec<Found>) -> Bench {
    let mut bench = Bench::new(TIMING);
    bench.sampler = Sampler::new(bench.system.clone(), bench.accessibility.clone(), TIMING)
        .unwrap()
        .with_ax_fields(ax_fields());
    bench.accessibility.0.lock().unwrap().found = found;
    bench
}

fn text(value: &str) -> Found {
    Found::Text(value.to_owned())
}

#[test]
fn an_application_the_person_did_not_turn_the_method_on_for_is_not_searched() {
    let mut bench = Bench::new(TIMING);
    bench.accessibility.0.lock().unwrap().found = vec![text("a project")];
    assert_eq!(bench.snapshot().method_field, None);
    assert_eq!(bench.accessibility.0.lock().unwrap().field_requests, 0);
}

#[test]
fn the_text_found_is_sent_with_the_window() {
    let mut bench = searching(vec![text("a project")]);
    assert_eq!(bench.snapshot().method_field.as_deref(), Some("a project"));
}

#[test]
fn a_window_is_searched_once_for_each_title() {
    let mut bench = searching(vec![text("a project")]);
    bench.snapshot();
    for _ in 0..3 {
        bench.tick();
    }
    assert_eq!(bench.accessibility.0.lock().unwrap().field_requests, 1);
    bench.accessibility.0.lock().unwrap().title = "other.rs".into();
    assert_eq!(bench.snapshot().method_field.as_deref(), Some("a project"));
    assert_eq!(bench.accessibility.0.lock().unwrap().field_requests, 2);
}

/// Runs `seconds` ticks and returns the seconds at which the window was
/// searched, and each change of the field sent, with its second (a heartbeat
/// repeats the field). The seconds count from 1 in each call, but the bench
/// clock goes on across calls, so the delays seen by a later call start in an
/// earlier one.
fn watch(bench: &mut Bench, seconds: u64) -> (Vec<u64>, Vec<(u64, Option<String>)>) {
    let mut searched = Vec::new();
    let mut sent: Vec<(u64, Option<String>)> = Vec::new();
    for second in 1..=seconds {
        let before = bench.accessibility.0.lock().unwrap().field_requests;
        if let Some(Input::Snapshot(snapshot)) = bench.tick()
            && sent
                .last()
                .is_none_or(|(_, last)| *last != snapshot.method_field)
        {
            sent.push((second, snapshot.method_field));
        }
        if bench.accessibility.0.lock().unwrap().field_requests > before {
            searched.push(second);
        }
    }
    (searched, sent)
}

#[test]
fn a_text_that_was_found_is_read_again_every_30_seconds() {
    let mut bench = searching(vec![text("a project")]);
    let (searched, sent) = watch(&mut bench, 100);
    assert_eq!(searched, [1, 31, 61, 91]);
    // The same text changes nothing.
    assert_eq!(sent, [(1, Some("a project".to_owned()))]);
}

#[test]
fn another_text_under_the_same_title_replaces_the_old_one() {
    // Two sessions of the same name in two projects (issue #205).
    let mut bench = searching(vec![text("project A"), text("project B")]);
    let (searched, sent) = watch(&mut bench, 40);
    assert_eq!(searched, [1, 31]);
    assert_eq!(
        sent,
        [
            (1, Some("project A".to_owned())),
            (31, Some("project B".to_owned())),
        ]
    );
}

#[test]
fn a_search_that_finds_nothing_keeps_the_text_once_and_then_drops_it() {
    for miss in [Found::Absent, Found::OverBudget] {
        let mut bench = searching(vec![text("a project"), miss]);
        let (searched, sent) = watch(&mut bench, 300);
        // The first search without a field keeps the text and repeats after
        // 2 seconds; the second one in a row drops it. Then the usual delays,
        // and a search every 30 seconds because this title has given a text.
        assert_eq!(sent, [(1, Some("a project".to_owned())), (33, None)]);
        assert_eq!(
            searched,
            [1, 31, 33, 35, 40, 55, 115, 145, 175, 205, 235, 265, 295]
        );
    }
}

#[test]
fn the_text_comes_back_after_a_drop() {
    let mut bench = searching(vec![
        text("a project"),
        Found::Absent,
        Found::Absent,
        text("a project"),
    ]);
    let (_, sent) = watch(&mut bench, 40);
    assert_eq!(
        sent,
        [
            (1, Some("a project".to_owned())),
            (33, None),
            (35, Some("a project".to_owned())),
        ]
    );
}

#[test]
fn a_confirmed_text_that_is_dropped_later_is_searched_again_after_2_seconds() {
    // The header shows up late: several misses first.
    let mut bench = searching(vec![
        Found::Absent,
        Found::Absent,
        Found::Absent,
        Found::Absent,
        text("project A"),
        text("project B"),
    ]);
    let (searched, _) = watch(&mut bench, 112);
    assert_eq!(searched, [1, 3, 8, 23, 83]);
    // The next read gives another text, and the title read-back fails.
    bench.accessibility.0.lock().unwrap().title_fails_after = Some(1);
    let (searched, _) = watch(&mut bench, 3);
    // The search, and another after 2 seconds, not after 30.
    assert_eq!(searched, [1, 3]);
}

#[test]
fn a_text_read_again_that_cannot_be_confirmed_keeps_the_backoff() {
    // The same text, a confirmed one: a failed title request keeps it.
    let mut bench = searching(vec![text("a project")]);
    watch(&mut bench, 30);
    bench.accessibility.0.lock().unwrap().title_fails_after = Some(1);
    let (_, sent) = watch(&mut bench, 20);
    assert_eq!(bench.accessibility.0.lock().unwrap().field_requests, 2);
    // No sample goes without the text, the one of the failed request included.
    let sent: Vec<_> = sent.into_iter().map(|(_, field)| field).collect();
    assert_eq!(sent, [Some("a project".to_owned())]);

    // Another text is not confirmed: it is dropped and searched again soon.
    let mut bench = searching(vec![text("project A"), text("project B")]);
    watch(&mut bench, 30);
    bench.accessibility.0.lock().unwrap().title_fails_after = Some(1);
    let (searched, sent) = watch(&mut bench, 4);
    assert_eq!(searched, [1, 3]);
    assert_eq!(sent.last(), Some(&(3, Some("project B".to_owned()))));
}

#[test]
fn a_search_cut_short_between_two_good_ones_changes_nothing() {
    let mut bench = searching(vec![
        text("a project"),
        Found::OverBudget,
        text("a project"),
    ]);
    let (searched, sent) = watch(&mut bench, 70);
    assert_eq!(searched, [1, 31, 33, 63]);
    assert_eq!(sent, [(1, Some("a project".to_owned()))]);
}

#[test]
fn a_title_that_never_gave_a_text_is_not_searched_every_30_seconds() {
    let mut bench = searching(vec![Found::Absent]);
    let (searched, _) = watch(&mut bench, 300);
    assert_eq!(searched, [1, 3, 8, 23, 83]);
}

#[test]
fn a_new_value_for_the_same_window_is_sent_at_once() {
    let mut bench = searching(vec![text("one")]);
    assert_eq!(bench.snapshot().method_field.as_deref(), Some("one"));
    // The title changes, so the window is searched again.
    bench.accessibility.0.lock().unwrap().title = "other.rs".into();
    bench.accessibility.0.lock().unwrap().found = vec![text("two")];
    assert_eq!(bench.snapshot().method_field.as_deref(), Some("two"));
}

#[test]
fn a_tree_without_web_content_asks_the_process_for_it_once() {
    let mut bench = searching(vec![
        Found::NoWebContent,
        Found::NoWebContent,
        text("a project"),
    ]);
    assert_eq!(bench.snapshot().method_field, None);
    assert_eq!(bench.accessibility.0.lock().unwrap().enable_requests, [1]);
    let mut found = None;
    for _ in 0..10 {
        if let Some(Input::Snapshot(snapshot)) = bench.tick() {
            found = found.or(snapshot.method_field);
        }
    }
    assert_eq!(found.as_deref(), Some("a project"));
    let screen = bench.accessibility.0.lock().unwrap();
    assert_eq!(screen.field_requests, 3);
    assert_eq!(screen.enable_requests, [1]);
}

#[test]
fn a_search_cut_short_or_a_tree_with_web_content_does_not_ask_for_it() {
    for miss in [Found::OverBudget, Found::Absent] {
        let mut bench = searching(vec![miss]);
        for _ in 0..5 {
            bench.tick();
        }
        let enabled = bench
            .accessibility
            .0
            .lock()
            .unwrap()
            .enable_requests
            .clone();
        assert_eq!(enabled, Vec::<i32>::new());
    }
}

#[test]
fn a_search_that_keeps_missing_backs_off_and_then_stops() {
    let mut bench = searching(vec![Found::Absent]);
    let mut searched_at = Vec::new();
    for second in 1..=300_u64 {
        let before = bench.accessibility.0.lock().unwrap().field_requests;
        bench.tick();
        if bench.accessibility.0.lock().unwrap().field_requests > before {
            searched_at.push(second);
        }
    }
    // The first search, then one after each delay of `FIELD_BACKOFF`.
    let mut expected = vec![1];
    for delay in FIELD_BACKOFF {
        expected.push(expected.last().unwrap() + delay.as_secs());
    }
    assert_eq!(searched_at, expected);
    assert_eq!(expected, [1, 3, 8, 23, 83]);
}

#[test]
fn a_new_title_after_giving_up_is_searched_at_once() {
    let mut bench = searching(vec![Found::Absent]);
    for _ in 0..100 {
        bench.tick();
    }
    assert_eq!(bench.accessibility.0.lock().unwrap().field_requests, 5);
    bench.accessibility.0.lock().unwrap().found = vec![text("a project")];
    bench.accessibility.0.lock().unwrap().title = "other.rs".into();
    assert_eq!(bench.snapshot().method_field.as_deref(), Some("a project"));
}

#[test]
fn a_text_that_is_too_long_or_empty_is_no_field() {
    for found in ["", &"x".repeat(300)] {
        let mut bench = searching(vec![text(found)]);
        assert_eq!(bench.snapshot().method_field, None);
    }
}

#[test]
fn a_cache_hit_does_not_read_the_title_a_second_time() {
    let mut bench = searching(vec![text("a project")]);
    let before = bench.accessibility.0.lock().unwrap().title_requests;
    assert_eq!(bench.snapshot().method_field.as_deref(), Some("a project"));
    // A search: the title to search for, and the check after it.
    let searched = bench.accessibility.0.lock().unwrap().title_requests;
    assert_eq!(searched - before, 2);
    // Heartbeats on a cache hit send the field after one read.
    let mut sent = None;
    for _ in 0..4 {
        if let Some(Input::Snapshot(snapshot)) = bench.tick() {
            sent = snapshot.method_field;
        }
    }
    let screen = bench.accessibility.0.lock().unwrap();
    assert_eq!(sent.as_deref(), Some("a project"));
    assert_eq!(screen.field_requests, 1);
    assert_eq!(screen.title_requests - searched, 4);
}

#[test]
fn a_failing_second_title_read_after_a_search_sends_no_field() {
    let mut bench = searching(vec![text("a project")]);
    bench.accessibility.0.lock().unwrap().title_fails_after = Some(1);
    assert_eq!(bench.snapshot().method_field, None);
    assert_eq!(bench.accessibility.0.lock().unwrap().field_requests, 1);
}

#[test]
fn an_opted_in_bundle_id_matches_without_regard_to_case() {
    let mut bench = searching(vec![text("a project")]);
    bench.system.0.lock().unwrap().front = Some(app(1, "COM.Example.Editor", "Editor"));
    assert_eq!(bench.snapshot().method_field.as_deref(), Some("a project"));
    assert_eq!(bench.accessibility.0.lock().unwrap().field_requests, 1);
}

#[test]
fn a_window_that_changed_during_the_search_gives_no_field() {
    let mut bench = searching(vec![text("a project")]);
    bench
        .accessibility
        .0
        .lock()
        .unwrap()
        .title_moves_after_field = Some("moved".into());
    assert_eq!(bench.snapshot().method_field, None);
}

#[test]
fn a_text_read_while_the_window_changed_is_not_used_when_the_title_returns() {
    let mut bench = searching(vec![text("the other project"), text("a project")]);
    let title = {
        let mut screen = bench.accessibility.0.lock().unwrap();
        screen.title_moves_after_field = Some("moved".into());
        screen.title.clone()
    };
    assert_eq!(bench.snapshot().method_field, None);
    // Back on the first tab before any sample saw the other one.
    bench.accessibility.0.lock().unwrap().title = title;
    assert_eq!(bench.snapshot().method_field.as_deref(), Some("a project"));
    assert_eq!(bench.accessibility.0.lock().unwrap().field_requests, 2);
}

#[test]
fn a_text_that_could_not_be_confirmed_is_searched_again_after_the_backoff() {
    let mut bench = searching(vec![text("unconfirmed"), text("a project")]);
    bench.accessibility.0.lock().unwrap().title_fails_after = Some(1);
    assert_eq!(bench.snapshot().method_field, None);
    bench.tick();
    assert_eq!(bench.accessibility.0.lock().unwrap().field_requests, 1);
    assert_eq!(bench.snapshot().method_field.as_deref(), Some("a project"));
    assert_eq!(bench.accessibility.0.lock().unwrap().field_requests, 2);
}

#[test]
fn a_failed_title_request_keeps_a_confirmed_text_and_the_backoff() {
    let mut bench = searching(vec![text("a project")]);
    assert_eq!(bench.snapshot().method_field.as_deref(), Some("a project"));
    bench.accessibility.0.lock().unwrap().title_fails_after = Some(1);
    let mut sent = None;
    for _ in 0..5 {
        if let Some(Input::Snapshot(snapshot)) = bench.tick() {
            sent = sent.or(snapshot.method_field);
        }
    }
    assert_eq!(sent.as_deref(), Some("a project"));
    assert_eq!(bench.accessibility.0.lock().unwrap().field_requests, 1);

    let mut bench = searching(vec![Found::Absent]);
    for _ in 0..100 {
        bench.tick();
    }
    bench.accessibility.0.lock().unwrap().title_fails_after = Some(1);
    for _ in 0..100 {
        bench.tick();
    }
    assert_eq!(bench.accessibility.0.lock().unwrap().field_requests, 5);
}

#[test]
fn a_browser_is_never_searched() {
    let mut bench = chrome();
    bench.sampler = Sampler::new(bench.system.clone(), bench.accessibility.clone(), TIMING)
        .unwrap()
        .with_ax_fields(HashMap::from([(
            "com.google.Chrome".to_owned(),
            FieldSpec {
                ancestor_levels: 3,
                band: 150,
                max_gap: 16,
            },
        )]));
    bench.accessibility.0.lock().unwrap().found = vec![text("a project")];
    let _ = bench.tick();
    assert_eq!(bench.accessibility.0.lock().unwrap().field_requests, 0);
}
