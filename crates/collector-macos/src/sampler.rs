//! The sampling loop of the macOS collector (`docs/architecture.md` §5),
//! written against traits for the system calls so that it is built and
//! tested on every platform.
//!
//! [`System`] is what answers at once: the frontmost application, the idle
//! time and the clocks. [`Accessibility`] and [`AppleEvents`] ask another
//! application and can block, so they run on a thread of their own and every
//! sample waits for it only for [`Timing::limit`].

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, PoisonError, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use horarium_collector_api::{
    AppRef, Input, MonotonicInstant, ReportedState, Signals, Snapshot, SnapshotSink,
};
use horarium_model::Timestamp;
use url::Url;

use crate::ax_field::{self, FieldSpec, Found};
use crate::session::{Session, SessionEvent};
use crate::tabs::{self, AppleEvents, Chromium, Memory, Verdict};
use crate::{Browser, browser};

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
    /// The pid of this process. The sampler does not record it.
    fn own_pid(&mut self) -> Option<i32>;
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
    /// A window; it never leaves the thread that asked for it. Two values are
    /// equal when they stand for the same window.
    type Window: Clone + PartialEq;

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

    /// The text that the `ax_field` method finds in the Accessibility tree of
    /// the window, whose pane it locates by `title` (ADR-0019). An implementation that has
    /// no tree to search says it was absent.
    fn field(&mut self, window: &Self::Window, title: &str, spec: FieldSpec) -> Found {
        let _ = (window, title, spec);
        Found::Absent
    }

    /// Asks an Electron application to build its web content tree, which some
    /// of them do only when an assistive technology says it is there. Called
    /// at most once for each process, and only for an application the person
    /// turned `ax_field` on for.
    fn enable_web_content(&mut self, pid: i32) {
        let _ = pid;
    }
}

/// How long one Accessibility request may wait for a busy application. The
/// macOS collector applies it to every request.
pub const AX_TIMEOUT: Duration = Duration::from_millis(250);

/// How long one Apple Event may wait for a busy browser.
pub const AE_TIMEOUT: Duration = Duration::from_millis(250);

/// What to record of a browser window whose private state cannot be known:
/// Safari, the Firefox family, and the Chromium family with Automation
/// declined (ADR-0014).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnknownPrivate {
    /// The application only: no title, document or address.
    #[default]
    Withhold,
    /// What can be read, private windows included, except a Chromium window
    /// with Automation declined whose title carries an incognito marker
    /// (ADR-0014).
    Record,
}

/// [`UnknownPrivate`] for each browser: a default, and the browsers that the
/// person opted in to record (ADR-0021).
///
/// A browser is named by its bundle identifier, as in [`browser`]. An
/// identifier that is not a known browser has no effect: a browser Horarium
/// does not know is recorded like any application.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnknownPrivatePolicy {
    default: UnknownPrivate,
    record: BTreeSet<String>,
}

impl UnknownPrivatePolicy {
    /// Withhold everywhere. This is the default.
    #[must_use]
    pub fn withhold() -> Self {
        Self::default()
    }

    /// Record the browsers named in `bundle_ids`, and withhold the others.
    #[must_use]
    pub fn record_for<I, S>(bundle_ids: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            default: UnknownPrivate::Withhold,
            record: bundle_ids.into_iter().map(Into::into).collect(),
        }
    }

    /// What to record of a window of the browser `bundle_id` whose private
    /// state cannot be known.
    #[must_use]
    pub fn for_browser(&self, bundle_id: &str) -> UnknownPrivate {
        if self.record.contains(bundle_id) {
            UnknownPrivate::Record
        } else {
            self.default
        }
    }
}

/// One policy for every browser.
impl From<UnknownPrivate> for UnknownPrivatePolicy {
    fn from(default: UnknownPrivate) -> Self {
        Self {
            default,
            record: BTreeSet::new(),
        }
    }
}

/// An [`UnknownPrivatePolicy`] that can be replaced while the collector runs.
/// Clones share one policy. A change applies from the next sample, in both
/// directions: a browser opted out stops being recorded at once, which is why
/// the policy is not fixed when the collector starts (ADR-0021).
#[derive(Clone, Debug, Default)]
pub struct PolicyHandle(Arc<RwLock<UnknownPrivatePolicy>>);

impl PolicyHandle {
    /// A handle holding `policy`.
    #[must_use]
    pub fn new(policy: impl Into<UnknownPrivatePolicy>) -> Self {
        Self(Arc::new(RwLock::new(policy.into())))
    }

    /// Replaces the policy.
    pub fn set(&self, policy: impl Into<UnknownPrivatePolicy>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = policy.into();
    }

    /// The policy now.
    #[must_use]
    pub fn get(&self) -> UnknownPrivatePolicy {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// What to record of a window of the browser `bundle_id` now.
    #[must_use]
    pub fn for_browser(&self, bundle_id: &str) -> UnknownPrivate {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .for_browser(bundle_id)
    }
}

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
    /// The browser to ask through Apple Events, if the application is one.
    browser: Option<(Browser, &'static str)>,
    unknown_private: UnknownPrivate,
    /// The method to run for the application, if the person turned it on.
    field: Option<FieldSpec>,
    /// When the sample that asks was taken.
    mono: MonotonicInstant,
}

enum Part {
    Title(Option<String>),
    Document(Option<String>),
    Url(Option<Url>),
    Field(Option<String>),
    Private,
    Done,
}

#[derive(Default)]
struct WindowFields {
    title: Option<String>,
    document: Option<PathBuf>,
    url: Option<Url>,
    method_field: Option<String>,
    private: bool,
}

/// The side of the Accessibility thread that the sampling thread holds.
struct Reader {
    requests: Sender<Request>,
    replies: Receiver<(u64, Part)>,
    seq: u64,
    /// The request the thread has not finished yet.
    busy: Option<u64>,
    last_pid: Option<i32>,
    unknown_private: PolicyHandle,
    /// Applications the person turned `ax_field` on for, by bundle identifier.
    fields: HashMap<String, FieldSpec>,
}

impl Reader {
    fn spawn<A: Accessibility + AppleEvents>(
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
                let mut memory = Memory::default();
                let mut fields = FieldMemory::default();
                for request in incoming {
                    let send = |part| outgoing.send((request.seq, part));
                    read_window(
                        &mut accessibility,
                        &mut memory,
                        &mut fields,
                        &request,
                        retry_after,
                        |part| {
                            // The sampler is gone; the loop ends on its own.
                            let _ = send(part);
                        },
                    );
                    let _ = send(Part::Done);
                }
            })?;
        Ok(Self {
            requests,
            replies,
            seq: 0,
            busy: None,
            last_pid: None,
            unknown_private: PolicyHandle::default(),
            fields: HashMap::new(),
        })
    }

    /// Makes the next request count as one after a switch: after a sleep or a
    /// lock an application often cannot answer at once.
    fn forget_application(&mut self) {
        self.last_pid = None;
    }

    /// What the focused window of `front` shows, as far as it was read within
    /// `limit`. A field that did not arrive is `None`. `mono` is when the
    /// sample was taken.
    fn read(&mut self, front: &FrontApp, limit: Duration, mono: MonotonicInstant) -> WindowFields {
        let pid = front.pid;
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
            browser: browser(&front.app.bundle_id),
            unknown_private: self.unknown_private.for_browser(&front.app.bundle_id),
            field: self
                .fields
                .get(&front.app.bundle_id.to_ascii_lowercase())
                .copied(),
            mono,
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
                Part::Url(url) => fields.url = url,
                Part::Field(field) => fields.method_field = field.as_deref().and_then(method_field),
                Part::Private => fields.private = true,
                Part::Done => {
                    self.busy = None;
                    break;
                }
            }
        }
        fields
    }
}

fn read_window<A: Accessibility + AppleEvents>(
    accessibility: &mut A,
    memory: &mut Memory<A::Window>,
    fields: &mut FieldMemory<A::Window>,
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
    match request.browser {
        // Nothing of the window is sent before it is known not to be private.
        Some((Browser::Chromium, _)) => {
            let title = accessibility.title(&window).ok().flatten();
            let document = accessibility.document(&window);
            let target = Chromium {
                pid: request.pid,
                window: &window,
                document: document.as_ref().map(Option::as_deref).map_err(|&e| e),
                unknown_private: request.unknown_private,
                title: title.as_deref(),
            };
            let verdict = tabs::inspect(
                memory,
                accessibility,
                &target,
                |asked| matches!(asked.focused_window(request.pid), Ok(Some(now)) if now == window),
            );
            match verdict {
                Verdict::Shown(url) => {
                    let document = document.ok().flatten();
                    if unchanged(accessibility, &window, title.as_ref(), document.as_ref()) {
                        // The address goes first: a sample that runs out of
                        // time never has a title without it.
                        send(Part::Url(url));
                        send(Part::Title(title));
                        send(Part::Document(document));
                    }
                }
                Verdict::Private => send(Part::Private),
                Verdict::Withheld => {}
            }
        }
        // Neither says whether a window is private (ADR-0014).
        Some((Browser::Safari | Browser::Firefox, _))
            if request.unknown_private == UnknownPrivate::Withhold => {}
        Some((kind, _)) => {
            // Without the page a browser's title would pass the exclusion of
            // its site, so nothing is sent until the address is settled.
            let Ok(document) = accessibility.document(&window) else {
                return;
            };
            let title = accessibility.title(&window).ok().flatten();
            let page = document.as_deref().and_then(tabs::web_address);
            let verdict = match page {
                None if kind == Browser::Safari => tabs::safari(
                    accessibility,
                    request.pid,
                    title.as_deref(),
                    |asked| matches!(asked.focused_window(request.pid), Ok(Some(now)) if now == window),
                ),
                page => Verdict::Shown(page),
            };
            if let Verdict::Shown(url) = verdict
                && unchanged(accessibility, &window, title.as_ref(), document.as_ref())
            {
                send(Part::Url(url));
                send(Part::Title(title));
                send(Part::Document(document));
            }
        }
        None => {
            let title = accessibility.title(&window).ok().flatten();
            send(Part::Title(title.clone()));
            send(Part::Document(
                accessibility.document(&window).ok().flatten(),
            ));
            // Browsers are not asked: their windows may be private, and the
            // arms above settle that first (ADR-0019).
            if let (Some(spec), Some(title)) = (request.field, title.as_deref()) {
                let (field, searched) = fields.read(
                    accessibility,
                    request.pid,
                    &window,
                    title,
                    spec,
                    request.mono,
                );
                if !searched {
                    // The title could not have changed during a search that
                    // did not run, and a failed read now must not drop a
                    // value that was already confirmed.
                    send(Part::Field(field));
                    return;
                }
                // A window that changed during the search gives no field, and
                // what was read may belong to the other tab: it must not be
                // there when the person comes back to this title.
                match accessibility.title(&window) {
                    Ok(now) if now.as_deref() == Some(title) => {
                        fields.confirm();
                        send(Part::Field(field));
                    }
                    Ok(_) => fields.forget(),
                    // No answer does not mean another title: an application
                    // that is slow must not be searched more often for it.
                    Err(_) => {
                        fields.discard_unconfirmed(request.mono);
                        // What is left was confirmed before and still holds.
                        send(Part::Field(fields.value.clone()));
                    }
                }
            }
        }
    }
}

/// How long after each search that found nothing the same window and title
/// are searched again; after the last one, not again until the title changes,
/// or every [`FIELD_RECHECK`] when this title gave a text before. An
/// application that builds its tree lazily has none just after it starts, and
/// a header can appear seconds after the window does.
pub(crate) const FIELD_BACKOFF: [Duration; 4] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(60),
];

/// How long a text that was found is trusted before the same window and title
/// are searched again, because another session with the same title in another
/// project looks the same from the title (ADR-0019, issue #205). The same
/// delay applies to a title that gave a text before, once the backoff is used
/// up.
pub(crate) const FIELD_RECHECK: Duration = Duration::from_secs(30);

/// The result of the last search, so that a window is searched when its title
/// changes and not on every sample, and a found text is read again every
/// [`FIELD_RECHECK`]. Only the last window and title are kept.
struct FieldMemory<W> {
    last: Option<(W, String)>,
    value: Option<String>,
    /// Whether the last search found a `value` that differs from the confirmed
    /// one and the window title has not been read back since.
    unconfirmed: bool,
    /// Searches of `last` that found nothing, or nothing that could be
    /// confirmed.
    misses: usize,
    /// When `last` may be searched again: after a miss, or to read a found
    /// text again. `None` before the first search of `last`, and after the
    /// last retry of a title that never gave a text.
    retry_at: Option<MonotonicInstant>,
    /// Whether `last` has given a text since its title was first seen.
    had_text: bool,
    /// Whether the search that came after a text was found found no field; a
    /// second one in a row drops the text.
    cut_short: bool,
    /// Processes that were asked to build their web content tree.
    enabled: HashSet<i32>,
}

impl<W> Default for FieldMemory<W> {
    fn default() -> Self {
        Self {
            last: None,
            value: None,
            unconfirmed: false,
            misses: 0,
            retry_at: None,
            had_text: false,
            cut_short: false,
            enabled: HashSet::new(),
        }
    }
}

impl<W: Clone + PartialEq> FieldMemory<W> {
    /// Drops the last result, so that the next sample searches again.
    fn forget(&mut self) {
        self.last = None;
    }

    /// Keeps the value: the window had the same title after the search.
    fn confirm(&mut self) {
        self.unconfirmed = false;
        // A confirmed text starts the backoff over, so that a later drop is
        // searched again after 2 s; an unconfirmed one does not, which bounds
        // the searches of an application whose title cannot be read.
        if self.value.is_some() {
            self.misses = 0;
        }
    }

    /// Counts a value that could not be confirmed as a miss. Only for the
    /// search just made: the title is not read back for a sample served from
    /// the cache, and a text equal to the one already confirmed stays.
    fn discard_unconfirmed(&mut self, now: MonotonicInstant) {
        if self.unconfirmed && self.value.take().is_some() {
            self.missed(now);
        }
    }

    fn missed(&mut self, now: MonotonicInstant) {
        let delay = FIELD_BACKOFF
            .get(self.misses)
            .copied()
            .or(self.had_text.then_some(FIELD_RECHECK));
        self.retry_at = delay.and_then(|delay| now.checked_add(delay));
        self.misses = self.misses.saturating_add(1);
    }

    /// Drops a text that the window no longer shows and starts the backoff.
    fn dropped(&mut self, now: MonotonicInstant) {
        self.value = None;
        self.cut_short = false;
        self.misses = 0;
        self.missed(now);
    }

    /// The value for `window` and whether the tree was searched on this call.
    /// A cached value, or a miss that is still being waited out, searches
    /// nothing.
    fn read<A: Accessibility<Window = W>>(
        &mut self,
        accessibility: &mut A,
        pid: i32,
        window: &W,
        title: &str,
        spec: FieldSpec,
        now: MonotonicInstant,
    ) -> (Option<String>, bool) {
        let same = self
            .last
            .as_ref()
            .is_some_and(|(last, text)| last == window && text == title);
        if same {
            let waiting = self.retry_at.is_none_or(|at| now < at);
            if waiting && (self.value.is_some() || self.misses > 0) {
                return (self.value.clone(), false);
            }
        } else {
            self.last = Some((window.clone(), title.to_owned()));
            self.value = None;
            self.misses = 0;
            self.retry_at = None;
            self.had_text = false;
            self.cut_short = false;
        }
        self.unconfirmed = false;
        let had = self.value.clone();
        let found = accessibility.field(window, title, spec);
        // Only a tree without web content is a reason to ask the application
        // to build it, once for each process. A walk cut short says nothing
        // about the tree.
        if found == Found::NoWebContent && self.enabled.insert(pid) {
            accessibility.enable_web_content(pid);
        }
        match found {
            Found::Text(text) => {
                self.unconfirmed = had.as_deref() != Some(text.as_str());
                self.value = Some(text);
                self.had_text = true;
                self.cut_short = false;
                self.retry_at = now.checked_add(FIELD_RECHECK);
            }
            // No field: a walk cut short says nothing about the window, and a
            // request that timed out looks like a complete walk, so the old
            // text stays once and the search is repeated soon.
            _ if had.is_some() && !self.cut_short => {
                self.cut_short = true;
                self.retry_at = now.checked_add(FIELD_BACKOFF[0]);
            }
            _ => {
                // A text that is no longer shown is dropped: a wrong value is
                // worse than none. This holds after two walks in a row cut
                // short too, so that a window always over budget does not keep
                // a text it may no longer show.
                if had.is_some() {
                    self.dropped(now);
                } else {
                    self.missed(now);
                }
            }
        }
        (self.value.clone(), true)
    }
}

/// Whether the window still has the title and `AXDocument` read before its
/// address was settled. A tab switch in between would pair the title of one
/// page with the address of another.
fn unchanged<A: Accessibility>(
    accessibility: &mut A,
    window: &A::Window,
    title: Option<&String>,
    document: Option<&String>,
) -> bool {
    accessibility.title(window).ok().flatten().as_ref() == title
        && accessibility.document(window).ok().flatten().as_ref() == document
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

/// The value of an extraction method as the snapshot carries it: without the
/// direction marks of a title, and not empty or longer than a name can be.
#[must_use]
pub fn method_field(raw: &str) -> Option<String> {
    window_title(raw).filter(|text| text.chars().count() <= ax_field::MAX_FIELD_CHARS)
}

/// The file named by an `AXDocument` value: a `file:` URL or an absolute path.
///
/// Browsers put the address of the page there. That is not a document and is
/// dropped: addresses belong in [`Snapshot::url`].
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
    pub fn new<A: Accessibility + AppleEvents>(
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

    /// Sets the policy for browser windows that may be private without the
    /// browser saying so. Without this call they are withheld.
    #[must_use]
    pub fn with_unknown_private(self, unknown_private: impl Into<UnknownPrivatePolicy>) -> Self {
        self.reader.unknown_private.set(unknown_private);
        self
    }

    /// Takes the policy from `handle`, so that whoever holds it can change the
    /// policy while this sampler runs.
    #[must_use]
    pub fn with_policy_handle(mut self, handle: PolicyHandle) -> Self {
        self.reader.unknown_private = handle;
        self
    }

    /// Takes a notification into account. Sample right after it, so that the
    /// state changes at the time of the event.
    pub fn session_event(&mut self, event: SessionEvent) {
        self.session.apply(event);
    }

    /// Turns the `ax_field` method on for the applications in `fields`, by
    /// bundle identifier. Without this call no application is searched.
    #[must_use]
    pub fn with_ax_fields(mut self, fields: HashMap<String, FieldSpec>) -> Self {
        // The platform compares bundle identifiers without regard to case, as
        // `Settings::enabled_methods` does.
        self.reader.fields = fields
            .into_iter()
            .map(|(bundle_id, spec)| (bundle_id.to_ascii_lowercase(), spec))
            .collect();
        self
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
            // This process is not activity. While Horarium is in front (the
            // dev binary is named `horarium-desktop`) there is nothing to
            // record.
            let own = self.system.own_pid();
            let Some(front) = self
                .system
                .frontmost()
                .filter(|front| Some(front.pid) != own)
            else {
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
            let window = self.reader.read(&front, self.timing.limit, mono);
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
            url: window.url,
            method_field: window.method_field,
            state,
            signals: Signals::default(),
            private: window.private,
        };
        let due = self.sent.as_ref().is_none_or(|sent| {
            sent.snapshot.as_ref().is_none_or(|last| {
                last.state != snapshot.state
                    || last.app != snapshot.app
                    || last.window_title != snapshot.window_title
                    || last.document != snapshot.document
                    || last.url != snapshot.url
                    || last.method_field != snapshot.method_field
                    || last.private != snapshot.private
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
        if event == SessionEvent::WillSleep {
            let (done, taken) = mpsc::channel::<()>();
            if self.0.send(Message::Session(event, Some(done))).is_ok() {
                // Ends with an error either way: nothing is ever sent.
                let _ = taken.recv_timeout(SLEEP_LIMIT);
            }
        } else {
            let _ = self.0.send(Message::Session(event, None));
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
