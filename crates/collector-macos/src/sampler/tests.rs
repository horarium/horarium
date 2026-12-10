use std::sync::{Arc, Mutex};

use horarium_collector_api::{Coalescer, PresenceState};
use horarium_model::{UtcInstant, Zone};

use super::*;

#[derive(Default)]
struct Desk {
    front: Option<FrontApp>,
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
    /// A document request blocks until this channel closes.
    stall_document: Option<Receiver<()>>,
}

#[derive(Clone, Default)]
struct FakeAccessibility(Arc<Mutex<Screen>>);

impl Accessibility for FakeAccessibility {
    type Window = ();

    fn focused_window(&mut self, _: i32) -> Result<Option<()>, AxFailure> {
        let mut screen = self.0.lock().unwrap();
        screen.window_requests += 1;
        if !screen.window_failures.is_empty() {
            return Err(screen.window_failures.remove(0));
        }
        Ok((!screen.no_window).then_some(()))
    }

    fn title(&mut self, (): &()) -> Result<Option<String>, AxFailure> {
        Ok(Some(self.0.lock().unwrap().title.clone()))
    }

    fn document(&mut self, (): &()) -> Result<Option<String>, AxFailure> {
        let stall = self.0.lock().unwrap().stall_document.take();
        if let Some(stall) = stall {
            let _ = stall.recv();
        }
        Ok(self.0.lock().unwrap().document.clone())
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
