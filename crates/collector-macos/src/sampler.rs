//! The sampling loop of the macOS collector (`docs/architecture.md` §5),
//! written against two traits for the system calls so that it is built and
//! tested on every platform.
//!
//! [`System`] is what answers at once: the frontmost application, the idle
//! time and the clocks. [`Accessibility`] asks another application and can
//! block, so it runs on a thread of its own and every sample waits for it only
//! for [`Timing::limit`].

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use horarium_collector_api::{
    AppRef, Input, MonotonicInstant, ReportedState, Signals, Snapshot, SnapshotSink,
};
use horarium_model::Timestamp;
use url::Url;

use crate::session::{Session, SessionEvent};

/// The application in front, as the sampler needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontApp {
    /// The process to ask about its window.
    pub pid: i32,
    /// Bundle identifier and name. The identifier is empty for a process that
    /// has none, such as a helper tool; the name is then all that tells it.
    pub app: AppRef,
}

/// The system calls that do not wait for another application.
pub trait System: Send + 'static {
    /// The frontmost application, if there is one.
    fn frontmost(&mut self) -> Option<FrontApp>;
    /// Time since the last input from a person.
    fn idle_for(&mut self) -> Duration;
    /// System time with its zone, and the monotonic clock.
    fn now(&mut self) -> (Timestamp, MonotonicInstant);
}

/// Why an Accessibility request gave nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxFailure {
    /// `kAXErrorCannotComplete` (-25204): the application did not answer.
    CannotComplete,
    /// Any other error, including a missing permission.
    Other,
}

/// The requests about a window. An application without a window or without
/// the attribute is `Ok(None)`, not a failure.
pub trait Accessibility: Send + 'static {
    /// A window; it never leaves the thread that asked for it.
    type Window;

    /// The focused window of the process.
    ///
    /// # Errors
    ///
    /// The application could not be asked.
    fn focused_window(&mut self, pid: i32) -> Result<Option<Self::Window>, AxFailure>;

    /// The title of the window.
    ///
    /// # Errors
    ///
    /// The application could not be asked.
    fn title(&mut self, window: &Self::Window) -> Result<Option<String>, AxFailure>;

    /// The `AXDocument` attribute of the window, as the application gives it.
    ///
    /// # Errors
    ///
    /// The application could not be asked.
    fn document(&mut self, window: &Self::Window) -> Result<Option<String>, AxFailure>;
}

/// How long one Accessibility request may wait for a busy application. The
/// macOS collector applies it to every request.
pub const AX_TIMEOUT: Duration = Duration::from_millis(250);

/// The intervals of the loop.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// How often the system is sampled.
    pub tick: Duration,
    /// An unchanged observation is sent again once this much time has passed.
    pub heartbeat: Duration,
    /// How long one sample waits for Accessibility.
    pub limit: Duration,
    /// The pause before the one retry after an application switch.
    pub retry_after: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            tick: Duration::from_secs(1),
            // Due on the third tick. A wake moves the ticks, and a slow sample
            // delays the next one to its end, so the sample that finds it due
            // can start up to `limit` later: with `limit` on top, two inputs
            // are still less than the 5 s of the `Collector` contract apart.
            heartbeat: Duration::from_millis(2500),
            // The retry after a switch: a request that ran into `AX_TIMEOUT`,
            // the pause, and three more requests that may each wait as long.
            limit: Duration::from_millis(1200),
            retry_after: Duration::from_millis(100),
        }
    }
}

struct Request {
    seq: u64,
    pid: i32,
    retry: bool,
}

enum Part {
    Title(Option<String>),
    Document(Option<String>),
    Done,
}

#[derive(Default)]
struct WindowFields {
    title: Option<String>,
    document: Option<PathBuf>,
}

/// The side of the Accessibility thread that the sampling thread holds.
struct Reader {
    requests: Sender<Request>,
    replies: Receiver<(u64, Part)>,
    seq: u64,
    /// The request the thread has not finished yet.
    busy: Option<u64>,
    last_pid: Option<i32>,
}

impl Reader {
    fn spawn<A: Accessibility>(
        mut accessibility: A,
        retry_after: Duration,
    ) -> std::io::Result<Self> {
        let (requests, incoming) = mpsc::channel::<Request>();
        let (outgoing, replies) = mpsc::channel();
        // Not joined: it ends by itself once `requests` is dropped, and a
        // request that hangs must not hang whoever stops the collector.
        thread::Builder::new()
            .name("horarium-ax".into())
            .spawn(move || {
                for request in incoming {
                    let send = |part| outgoing.send((request.seq, part));
                    read_window(&mut accessibility, &request, retry_after, |part| {
                        // The sampler is gone; the loop ends on its own.
                        let _ = send(part);
                    });
                    let _ = send(Part::Done);
                }
            })?;
        Ok(Self {
            requests,
            replies,
            seq: 0,
            busy: None,
            last_pid: None,
        })
    }

    /// Makes the next request count as one after a switch: after a sleep or a
    /// lock an application often cannot answer at once.
    fn forget_application(&mut self) {
        self.last_pid = None;
    }

    /// What the focused window of `pid` shows, as far as it was read within
    /// `limit`. A field that did not arrive is `None`.
    fn read(&mut self, pid: i32, limit: Duration) -> WindowFields {
        let mut fields = WindowFields::default();
        // Only the end of an abandoned request matters; its fields belong to
        // an earlier sample.
        while let Ok((seq, part)) = self.replies.try_recv() {
            if matches!(part, Part::Done) && self.busy == Some(seq) {
                self.busy = None;
            }
        }
        // Requests are not queued behind one that is still running.
        if self.busy.is_some() {
            return fields;
        }
        self.seq += 1;
        let request = Request {
            seq: self.seq,
            pid,
            retry: self.last_pid != Some(pid),
        };
        if self.requests.send(request).is_err() {
            return fields;
        }
        self.last_pid = Some(pid);
        self.busy = Some(self.seq);
        let deadline = Instant::now() + limit;
        while let Ok((seq, part)) = self
            .replies
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            if seq != self.seq {
                continue;
            }
            match part {
                Part::Title(title) => fields.title = title.as_deref().and_then(window_title),
                Part::Document(document) => {
                    fields.document = document.as_deref().and_then(document_file);
                }
                Part::Done => {
                    self.busy = None;
                    break;
                }
            }
        }
        fields
    }
}

fn read_window<A: Accessibility>(
    accessibility: &mut A,
    request: &Request,
    retry_after: Duration,
    mut send: impl FnMut(Part),
) {
    let mut window = accessibility.focused_window(request.pid);
    // An application that was just activated often cannot answer the first
    // request yet (check P1).
    if request.retry && matches!(window, Err(AxFailure::CannotComplete)) {
        thread::sleep(retry_after);
        window = accessibility.focused_window(request.pid);
    }
    let Ok(Some(window)) = window else {
        return;
    };
    send(Part::Title(accessibility.title(&window).ok().flatten()));
    send(Part::Document(
        accessibility.document(&window).ok().flatten(),
    ));
}

/// A title without the Unicode direction marks, embeddings, overrides and
/// isolates that some applications wrap names in; an empty title is none.
#[must_use]
pub fn window_title(raw: &str) -> Option<String> {
    let title: String = raw
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
            )
        })
        .collect();
    (!title.is_empty()).then_some(title)
}

/// The file named by an `AXDocument` value: a `file:` URL or an absolute path.
///
/// Browsers put the address of the page there. That is not a document and is
/// dropped: addresses belong in [`Snapshot::url`], which this collector leaves
/// empty until it can tell private windows apart.
#[must_use]
pub fn document_file(raw: &str) -> Option<PathBuf> {
    match Url::parse(raw) {
        Ok(mut url) if url.scheme() == "file" => {
            // A terminal may name the machine in the URL of its directory.
            url.set_host(Some("localhost")).ok()?;
            url.to_file_path().ok()
        }
        Ok(_) => None,
        Err(_) => raw.starts_with('/').then(|| PathBuf::from(raw)),
    }
}

/// What was last sent to the sink.
struct Sent {
    /// `None` for a gap.
    snapshot: Option<Snapshot>,
    mono: MonotonicInstant,
}

/// Takes one sample at a time and decides whether it is worth sending.
pub struct Sampler<S> {
    system: S,
    reader: Reader,
    timing: Timing,
    sent: Option<Sent>,
    /// The idle time of the previous sample, sent or not.
    idle_for: Duration,
    session: Session,
}

impl<S: System> Sampler<S> {
    /// Starts the Accessibility thread.
    ///
    /// # Errors
    ///
    /// The thread cannot be created.
    pub fn new<A: Accessibility>(
        system: S,
        accessibility: A,
        timing: Timing,
    ) -> std::io::Result<Self> {
        Ok(Self {
            system,
            reader: Reader::spawn(accessibility, timing.retry_after)?,
            timing,
            sent: None,
            idle_for: Duration::ZERO,
            session: Session::default(),
        })
    }

    /// Takes a notification into account. Sample right after it, so that the
    /// state changes at the time of the event.
    pub fn session_event(&mut self, event: SessionEvent) {
        self.session.apply(event);
    }

    /// Reads the system once. While locked or asleep it does not look at the
    /// screen. Returns an input when something other than the
    /// idle time changed, when the heartbeat is due, or when a person came
    /// back after a pause.
    pub fn sample(&mut self) -> Option<Input> {
        let (at, mono) = self.system.now();
        let idle_for = self.system.idle_for();
        let returned = self.idle_for >= self.timing.heartbeat && idle_for < self.idle_for;
        self.idle_for = idle_for;

        let state = self.session.state();
        let (app, window) = if state == ReportedState::Active {
            let Some(front) = self.system.frontmost() else {
                // Nothing to record; one gap says so.
                if self
                    .sent
                    .as_ref()
                    .is_none_or(|sent| sent.snapshot.is_none())
                {
                    return None;
                }
                self.sent = Some(Sent {
                    snapshot: None,
                    mono,
                });
                return Some(Input::Gap { at, mono, idle_for });
            };
            let window = self.reader.read(front.pid, self.timing.limit);
            (front.app, window)
        } else {
            self.reader.forget_application();
            // The screen was not read: an empty application, as documented on
            // `Snapshot::app`.
            let nobody = AppRef {
                bundle_id: String::new(),
                name: String::new(),
            };
            (nobody, WindowFields::default())
        };
        let snapshot = Snapshot {
            at,
            mono,
            idle_for,
            app,
            window_title: window.title,
            document: window.document,
            url: None,
            state,
            signals: Signals::default(),
            // Private windows cannot be told apart yet (#63).
            private: false,
        };
        let due = self.sent.as_ref().is_none_or(|sent| {
            sent.snapshot.as_ref().is_none_or(|last| {
                last.state != snapshot.state
                    || last.app != snapshot.app
                    || last.window_title != snapshot.window_title
                    || last.document != snapshot.document
            }) || mono
                .checked_duration_since(sent.mono)
                .is_none_or(|elapsed| elapsed >= self.timing.heartbeat)
        });
        if !(due || returned) {
            return None;
        }
        self.sent = Some(Sent {
            snapshot: Some(snapshot.clone()),
            mono,
        });
        Some(snapshot.into())
    }

    /// The gap that closes the stream when collection stops, if anything was
    /// being observed.
    pub fn stop(&mut self) -> Option<Input> {
        self.sent.take()?.snapshot?;
        let (at, mono) = self.system.now();
        let idle_for = self.system.idle_for();
        Some(Input::Gap { at, mono, idle_for })
    }
}

enum Message {
    Wake,
    /// The sender, if any, is dropped once the sink has had what the event
    /// changed.
    Session(SessionEvent, Option<Sender<()>>),
    Stop,
}

/// How long the report of a coming sleep waits for the sampling thread: a
/// sample in progress, then the one for the event.
const SLEEP_LIMIT: Duration = Duration::from_secs(3);

/// Asks the sampling thread for a sample before its next tick.
#[derive(Clone)]
pub struct Waker(Sender<Message>);

impl Waker {
    /// Does nothing once the loop has stopped.
    pub fn wake(&self) {
        let _ = self.0.send(Message::Wake);
    }

    /// Passes a notification to the loop, which samples at once.
    ///
    /// For [`SessionEvent::WillSleep`] it returns only when the sink has had
    /// the asleep input, or after 3 s: the computer waits for the observer of
    /// that notification, and sleeps once it returns. So the sink must not
    /// wait for the thread that reports. Does nothing once the loop has
    /// stopped.
    pub fn report(&self, event: SessionEvent) {
        let (done, taken) = mpsc::channel::<()>();
        let waits = event == SessionEvent::WillSleep;
        let message = Message::Session(event, waits.then_some(done));
        if self.0.send(message).is_ok() && waits {
            // Ends with an error either way: nothing is ever sent.
            let _ = taken.recv_timeout(SLEEP_LIMIT);
        }
    }
}

/// The running sampling thread. Dropping it stops the collection and waits
/// until the sink has had the closing gap.
/// A sample in progress finishes first, so the drop can block the caller for
/// up to `Timing::limit` plus the time the sink takes.
pub struct SamplingLoop {
    messages: Sender<Message>,
    thread: Option<JoinHandle<()>>,
}

impl SamplingLoop {
    /// Samples at once, then every tick and on every wake, and gives the
    /// inputs to `sink` on the new thread.
    ///
    /// # Errors
    ///
    /// The thread cannot be created.
    pub fn spawn<S: System>(
        mut sampler: Sampler<S>,
        mut sink: SnapshotSink,
    ) -> std::io::Result<Self> {
        let (messages, incoming) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("horarium-sampler".into())
            .spawn(move || {
                // Held until the sample after the event has been delivered.
                let mut waiting = None;
                loop {
                    let next = Instant::now() + sampler.timing.tick;
                    if let Some(input) = sampler.sample() {
                        sink(input);
                    }
                    drop(waiting.take());
                    match incoming.recv_timeout(next.saturating_duration_since(Instant::now())) {
                        Ok(Message::Wake) | Err(RecvTimeoutError::Timeout) => {}
                        Ok(Message::Session(event, done)) => {
                            sampler.session_event(event);
                            waiting = done;
                        }
                        Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                if let Some(gap) = sampler.stop() {
                    sink(gap);
                }
            })?;
        Ok(Self {
            messages,
            thread: Some(thread),
        })
    }

    /// A handle that makes the loop sample early.
    #[must_use]
    pub fn waker(&self) -> Waker {
        Waker(self.messages.clone())
    }
}

impl Drop for SamplingLoop {
    fn drop(&mut self) {
        let _ = self.messages.send(Message::Stop);
        if let Some(thread) = self.thread.take() {
            // A panic of the sink has already been reported by the thread.
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests;
