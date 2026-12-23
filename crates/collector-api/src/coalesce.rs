//! Turning a stream of inputs into closed raw spans (ADR-0010).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use horarium_model::{Span, Timestamp, UtcInstant, Zone};
use url::Url;

use crate::{AppRef, Input, MonotonicInstant, PresenceState, ReportedState, Signals, Snapshot};

/// The settings of a [`Coalescer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoalescerConfig {
    /// Time without input or other signs of presence after which the person is
    /// idle. Three minutes by default (architecture §5).
    pub idle_threshold: Duration,
    /// The longest silence between two inputs, while `Active`, over which the
    /// earlier observation is still taken to hold. After a longer one, the
    /// time in between is not recorded.
    pub max_silence: Duration,
    /// How far the system clock may run ahead of the monotonic clock between
    /// two inputs before it counts as a jump.
    pub clock_step_tolerance: Duration,
    /// How far the position of the timeline may lie ahead of the system clock
    /// where a run starts. Beyond it the run starts at the system time, in a
    /// new [`Timeline`] (ADR-0016). A lead of exactly this much is kept.
    pub max_lead: Duration,
}

impl Default for CoalescerConfig {
    fn default() -> Self {
        Self {
            idle_threshold: Duration::from_mins(3),
            max_silence: Duration::from_secs(30),
            clock_step_tolerance: Duration::from_secs(2),
            max_lead: Duration::from_hours(24),
        }
    }
}

/// The number of a stretch of recorded time that follows one rule: its spans do
/// not overlap, and a run starts no earlier than where the previous one ended
/// (ADR-0016).
///
/// A new timeline starts when a run would otherwise start further ahead of the
/// system clock than [`CoalescerConfig::max_lead`]. Where two timelines cover
/// the same instant, the higher number is the one the clock has caught up
/// with, and the one that counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timeline(u32);

impl Timeline {
    /// The timeline with this number.
    #[must_use]
    pub const fn new(number: u32) -> Self {
        Self(number)
    }

    /// The number.
    #[must_use]
    pub const fn number(self) -> u32 {
        self.0
    }

    /// The timeline after this one, or this one at the largest number.
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// What was in front during a span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Content {
    /// The application in front.
    pub app: AppRef,
    /// The title of the focused window.
    pub window_title: Option<String>,
    /// The path of the document in the window.
    pub document: Option<PathBuf>,
    /// The page address.
    pub url: Option<Url>,
    /// The value an extraction method read from the window, as in
    /// [`Snapshot::method_field`].
    pub method_field: Option<String>,
    /// Signs of presence other than input.
    pub signals: Signals,
}

/// A stretch of time during which the observation did not change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawSpan {
    /// When, and in which recording zone. Never empty.
    pub span: Span,
    /// Whether somebody was there.
    pub state: PresenceState,
    /// What was in front. `None` exactly when `state` is `Locked` or `Asleep`:
    /// nothing is recorded about the screen then. `Idle` spans keep it.
    pub content: Option<Content>,
    /// The timeline the span belongs to.
    pub timeline: Timeline,
}

/// The observation that still holds: what the next input extends or ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenSpan {
    /// When it began, with the recording zone.
    pub since: Timestamp,
    /// Whether somebody was there.
    pub state: PresenceState,
    /// What is in front, as in [`RawSpan::content`].
    pub content: Option<Content>,
}

/// A part of the timeline that has not been released yet.
#[derive(Clone, Debug)]
struct Piece {
    timeline: Timeline,
    start: UtcInstant,
    end: UtcInstant,
    zone: Zone,
    state: PresenceState,
    content: Option<Content>,
}

impl Piece {
    fn same_observation(&self, other: &Self) -> bool {
        self.timeline == other.timeline
            && self.state == other.state
            && self.zone == other.zone
            && self.content == other.content
    }

    fn raw_span(&self) -> Option<RawSpan> {
        if self.start >= self.end {
            return None;
        }
        let start = Timestamp::new(self.start, self.zone.clone());
        // `Span::new` fails only when the end is before the start, which the
        // check above rules out. Dropping the piece here would lose recorded
        // time silently, so a failure is a bug and panics.
        let span = Span::new(start, self.end).expect("the start is before the end");
        Some(RawSpan {
            span,
            state: self.state,
            content: self.content.clone(),
            timeline: self.timeline,
        })
    }
}

/// The previous input of the current unbroken run.
#[derive(Clone, Copy, Debug)]
struct Seen {
    /// Its system time.
    wall: UtcInstant,
    mono: MonotonicInstant,
    /// Its place on the timeline.
    time: UtcInstant,
}

/// `duration` before `time`.
fn before(time: UtcInstant, duration: Duration) -> UtcInstant {
    time.checked_sub(duration).unwrap_or(UtcInstant::MIN)
}

/// Merges consecutive identical snapshots into raw spans.
///
/// # Time
///
/// All boundaries lie on one timeline, anchored at the start of a run and
/// advanced by the monotonic clock. So the next span starts
/// exactly where the previous one ends, and a jump of the system clock does not
/// change a duration. An observation holds until the next input; the last one
/// of a stream therefore adds no time.
///
/// A run starts at the system time, but no earlier than the last position,
/// which is the place of the latest snapshot or gap, plus the monotonic time
/// since it. So a system clock set back cannot put a run on time that has
/// already passed, be it recorded, withheld by a gap or silent. Only the
/// monotonic time is lost with the process: after a restart a run starts no
/// earlier than the end passed to [`Coalescer::resume_after`].
///
/// A run is broken, and the time up to the next input left unrecorded, by
/// [`Input::Gap`], by a silence longer than [`CoalescerConfig::max_silence`],
/// by a monotonic clock that goes backwards, and by a system clock that jumps
/// forward. A system clock set back does not break a run. Silence while locked or asleep is
/// expected and covered up to the system time of the next input.
///
/// # Idle time
///
/// When the threshold is reached, the person has been idle since the last
/// input, not since the moment of detection. Because a window can change by
/// itself after that moment, a closed stretch is held back until it can no
/// longer turn out to be idle: it is released once later input is seen, once
/// idleness is declared, or at a lock, sleep or break. [`Coalescer::unreleased`]
/// shows what is held.
///
/// The coalescer reads no clock, so the same inputs give the same spans.
#[derive(Clone, Debug, Default)]
pub struct Coalescer {
    config: CoalescerConfig,
    /// Contiguous unreleased pieces. The last one is still open.
    held: VecDeque<Piece>,
    seen: Option<Seen>,
    /// The place on the timeline of the latest snapshot or gap, and its
    /// monotonic time, which [`Coalescer::resume_after`] does not know.
    /// Outlives the run.
    last: Option<(UtcInstant, Option<MonotonicInstant>)>,
    /// The latest moment of the current run at which somebody was there.
    last_presence: Option<UtcInstant>,
    /// The timeline a run that starts now, or the current one, belongs to.
    timeline: Timeline,
}

impl Coalescer {
    /// A coalescer with the given settings.
    #[must_use]
    pub fn new(config: CoalescerConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    /// Starts no span of `timeline` before `end`. Pass the timeline and the end
    /// of the latest stored span after a restart, so that a system clock set
    /// back in between cannot make spans of one timeline overlap
    /// (architecture §7). If `end` lies further ahead of the system clock than
    /// [`CoalescerConfig::max_lead`] when the first run starts, that run is in
    /// the next timeline.
    #[must_use]
    pub fn resume_after(mut self, timeline: Timeline, end: UtcInstant) -> Self {
        let end = self.last.map_or(end, |(time, _)| time.max(end));
        self.last = Some((end, None));
        self.timeline = timeline;
        self
    }

    /// Takes the next input and returns the spans it settles, in time order.
    /// A returned span is final: no later input changes it.
    #[must_use = "released spans are not returned again"]
    pub fn push(&mut self, input: Input) -> Vec<RawSpan> {
        let mut released = Vec::new();
        match input {
            Input::Snapshot(snapshot) => self.snapshot(*snapshot, &mut released),
            Input::Gap { at, mono, idle_for } => {
                self.gap(at.instant(), mono, idle_for, &mut released);
            }
        }
        released
    }

    /// Ends the run and returns everything still held. The coalescer is then
    /// ready for a new run, which will not overlap what it has returned.
    ///
    /// The last position is kept, as a running stream may be flushed. Another
    /// stream, whose monotonic clock has its own origin, takes a new coalescer
    /// ([`Coalescer::resume_after`]).
    #[must_use = "released spans are not returned again"]
    pub fn finish(&mut self) -> Vec<RawSpan> {
        let mut released = Vec::new();
        self.end_run(&mut released);
        released
    }

    /// The spans not released yet, as they stand, the open one last. A later
    /// input can still extend them, split them or turn their end idle. This is
    /// what a store checkpoints against a crash.
    #[must_use]
    pub fn unreleased(&self) -> Vec<RawSpan> {
        self.held.iter().filter_map(Piece::raw_span).collect()
    }

    /// The observation of the latest snapshot, or `None` if no run is open.
    /// Right after a change it has no length yet, so
    /// [`Coalescer::unreleased`] does not list it.
    #[must_use]
    pub fn open_span(&self) -> Option<OpenSpan> {
        self.held.back().map(|piece| OpenSpan {
            since: Timestamp::new(piece.start, piece.zone.clone()),
            state: piece.state,
            content: piece.content.clone(),
        })
    }

    /// Where the current timeline is at a reading of the clocks: where a run
    /// that started with it would start, unless it lies further ahead of `wall`
    /// than [`CoalescerConfig::max_lead`], which starts a new timeline at
    /// `wall`. It is no earlier than anything recorded or withheld so far in
    /// this timeline, and runs ahead of `wall` after the system clock was set
    /// back.
    #[must_use]
    pub fn timeline_at(&self, wall: UtcInstant, mono: MonotonicInstant) -> UtcInstant {
        self.position(wall, mono)
    }

    fn snapshot(&mut self, snapshot: Snapshot, released: &mut Vec<RawSpan>) {
        let wall = snapshot.at.instant();
        let time = self.advance(wall, snapshot.mono, snapshot.idle_for, released);
        let away = snapshot.state != ReportedState::Active;

        // Somebody was there: at the last input, or right now if a signal says
        // so. A lock or sleep says nothing about signals.
        let presence = if !away && snapshot.signals.presence() {
            time
        } else {
            before(time, snapshot.idle_for)
        };
        let last_presence = self.saw_presence(presence);

        // The same rule for the time that has just passed: this is also how
        // idle time before a lock is found.
        let idle = self.is_idle(time);
        if idle {
            self.mark_idle_since(last_presence);
        }

        let piece = Piece {
            timeline: self.timeline,
            start: time,
            end: time,
            zone: snapshot.at.zone().clone(),
            state: match snapshot.state {
                ReportedState::Active if idle => PresenceState::Idle,
                ReportedState::Active => PresenceState::Active,
                ReportedState::Locked => PresenceState::Locked,
                ReportedState::Asleep => PresenceState::Asleep,
            },
            content: (!away).then_some(Content {
                app: snapshot.app,
                window_title: snapshot.window_title,
                document: snapshot.document,
                url: snapshot.url,
                method_field: snapshot.method_field,
                signals: snapshot.signals,
            }),
        };
        match self.held.back() {
            Some(open) if open.same_observation(&piece) => {}
            // An empty open piece was never observed for any time.
            Some(open) if open.start == open.end => {
                self.held.pop_back();
                if !self.held.back().is_some_and(|p| p.same_observation(&piece)) {
                    self.held.push_back(piece);
                }
            }
            _ => self.held.push_back(piece),
        }

        // Closed pieces that cannot turn idle any more.
        let settled = if away || idle {
            UtcInstant::MAX
        } else {
            last_presence
        };
        while self.held.len() > 1
            && self
                .held
                .front()
                .is_some_and(|p| p.state != PresenceState::Active || p.end <= settled)
        {
            self.release_front(released);
        }

        self.last = Some((time, Some(snapshot.mono)));
        self.seen = Some(Seen {
            wall,
            mono: snapshot.mono,
            time,
        });
    }

    fn gap(
        &mut self,
        wall: UtcInstant,
        mono: MonotonicInstant,
        idle_for: Duration,
        released: &mut Vec<RawSpan>,
    ) {
        if self.seen.is_none() {
            // Nothing to close, but the withheld time starts here.
            self.last = Some((self.start_run(wall, mono), Some(mono)));
            return;
        }
        let time = self.advance(wall, mono, idle_for, released);
        // `advance` ends the run itself if the gap comes after a break.
        if self.seen.is_some() {
            let last_presence = self.saw_presence(before(time, idle_for));
            if self.is_idle(time) {
                self.mark_idle_since(last_presence);
            }
        }
        self.last = Some((time, Some(mono)));
        self.end_run(released);
    }

    /// Places an input on the timeline and extends the open piece up to it, or
    /// ends the run if the time in between was not observed.
    fn advance(
        &mut self,
        wall: UtcInstant,
        mono: MonotonicInstant,
        idle_for: Duration,
        released: &mut Vec<RawSpan>,
    ) -> UtcInstant {
        let Some(seen) = self.seen else {
            return self.start_run(wall, mono);
        };
        let away = self.held.back().is_some_and(|p| p.content.is_none());
        let step = mono.checked_duration_since(seen.mono);
        let derived = step
            .and_then(|step| seen.time.checked_add(step).ok())
            .unwrap_or(seen.time);

        let time = match step {
            // The monotonic clock may have stopped during sleep, and a locked
            // Mac can sleep without reporting `Asleep`. That cannot be told
            // apart from a forward jump of the system clock, so both extend the
            // non-active span up to the system time (ADR-0010).
            Some(_) if away => derived.max(wall),
            Some(step) if !self.broken(step, seen.wall, wall) => derived,
            _ => {
                // The input age of the new observation still tells whether
                // the time up to the last observation was idle.
                // Idleness is judged on the old timeline's position, which a new
                // timeline would leave far behind.
                let resumed = self.position(wall, mono);
                if self
                    .held
                    .back()
                    .is_some_and(|p| p.content.as_ref().is_some_and(|c| c.signals.presence()))
                {
                    self.saw_presence(seen.time);
                }
                let last_presence = self.saw_presence(before(resumed, idle_for));
                if self.is_idle(resumed) {
                    self.mark_idle_since(last_presence);
                }
                self.end_run(released);
                return self.start_run(wall, mono);
            }
        };
        if let Some(open) = self.held.back_mut() {
            open.end = time;
            // A signal that was on covers the time up to this input.
            if open.content.as_ref().is_some_and(|c| c.signals.presence()) {
                self.last_presence = Some(time);
            }
        }
        time
    }

    fn broken(&self, step: Duration, wall_before: UtcInstant, wall: UtcInstant) -> bool {
        let jumped = step
            .checked_add(self.config.clock_step_tolerance)
            .and_then(|limit| wall_before.checked_add(limit).ok())
            .is_some_and(|limit| wall > limit);
        step > self.config.max_silence || jumped
    }

    /// The position on the current timeline: the system time, but no earlier
    /// than the last position plus the monotonic time since it. A monotonic
    /// time that is unknown or went backwards adds nothing.
    fn position(&self, wall: UtcInstant, mono: MonotonicInstant) -> UtcInstant {
        let Some((time, at)) = self.last else {
            return wall;
        };
        let elapsed = at
            .and_then(|at| mono.checked_duration_since(at))
            .unwrap_or_default();
        wall.max(time.checked_add(elapsed).unwrap_or(time))
    }

    /// Where a run that starts with this input starts. That is the position,
    /// unless it lies further ahead of the system time than
    /// [`CoalescerConfig::max_lead`]: then it is the system time, and the run
    /// is in a new timeline, which nothing recorded can pin (ADR-0016). The
    /// caller sets the last position afterwards.
    fn start_run(&mut self, wall: UtcInstant, mono: MonotonicInstant) -> UtcInstant {
        let position = self.position(wall, mono);
        let ahead = position.duration_since(wall).unsigned_abs();
        if position > wall && ahead > self.config.max_lead {
            self.timeline = self.timeline.next();
            self.last = None;
            return wall;
        }
        position
    }

    /// Records that somebody was there at `time` and returns the latest such
    /// moment of the run.
    fn saw_presence(&mut self, time: UtcInstant) -> UtcInstant {
        let latest = self.last_presence.map_or(time, |last| last.max(time));
        self.last_presence = Some(latest);
        latest
    }

    fn is_idle(&self, now: UtcInstant) -> bool {
        self.last_presence.is_some_and(|last| {
            now > last && now.duration_since(last).unsigned_abs() >= self.config.idle_threshold
        })
    }

    /// Turns the held active time after `since` into idle time.
    fn mark_idle_since(&mut self, since: UtcInstant) {
        let mut marked = VecDeque::with_capacity(self.held.len() + 1);
        for mut piece in self.held.drain(..) {
            if piece.state == PresenceState::Active && piece.end > since {
                if piece.start < since {
                    let mut head = piece.clone();
                    head.end = since;
                    piece.start = since;
                    marked.push_back(head);
                }
                piece.state = PresenceState::Idle;
            } else if piece.state == PresenceState::Active && piece.start >= since {
                // The empty open piece.
                piece.state = PresenceState::Idle;
            }
            marked.push_back(piece);
        }
        self.held = marked;
    }

    fn release_front(&mut self, released: &mut Vec<RawSpan>) {
        if let Some(piece) = self.held.pop_front()
            && let Some(span) = piece.raw_span()
        {
            released.push(span);
        }
    }

    fn end_run(&mut self, released: &mut Vec<RawSpan>) {
        while !self.held.is_empty() {
            self.release_front(released);
        }
        self.seen = None;
        self.last_presence = None;
    }
}
