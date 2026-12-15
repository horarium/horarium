//! `today` and `status`.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::time::Duration;

use horarium_collector_api::{AppRef, PresenceState, RawSpan};
use horarium_model::{Date, Interval, Timestamp, UtcInstant};
use horarium_store::StoreError;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use serde::Serialize;

use crate::{Paused, Recorder};

/// How long a collector may go without a snapshot or a heartbeat before
/// [`Status::silent_for`] is set.
///
/// While the session is active a collector reports at least every 5 seconds,
/// the loss limit of architecture §1. One further second is the margin, so a
/// sample that finishes just after that limit is not reported as silence.
pub const SILENT_AFTER: Duration = Duration::from_secs(6);

/// The active time of one day.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Today {
    /// The local date asked about.
    pub date: Date,
    /// All active time of that date: the sum of the rows.
    pub total: Duration,
    /// By application and window title, the longest first.
    pub rows: Vec<TodayRow>,
}

/// The active time spent in one window title of one application.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TodayRow {
    /// The application. Of one that was renamed, the latest name.
    pub app: App,
    /// The title after the privacy filter.
    pub window_title: Option<String>,
    /// The active time.
    pub duration: Duration,
}

/// An application.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct App {
    /// The bundle identifier.
    pub bundle_id: String,
    /// The name shown to people.
    pub name: String,
}

impl From<AppRef> for App {
    fn from(app: AppRef) -> Self {
        Self {
            bundle_id: app.bundle_id,
            name: app.name,
        }
    }
}

/// What is being recorded now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    /// Whether the recorder has taken an input and was not finished or paused
    /// since.
    /// An input that [`Recorder::record`] refused as out of range is not taken;
    /// one whose write failed is, because the store keeps it in memory and
    /// writes it with the next call. This stays true when a collector stops
    /// sending: the recording path is still running. [`Status::silent_for`]
    /// says for how long nothing has arrived.
    pub recording: bool,
    /// How long since the last snapshot or heartbeat, when that is longer than
    /// [`SILENT_AFTER`]. `None` when nothing is being recorded, when an input
    /// arrived within the limit, or when that input is ahead of `now`.
    pub silent_for: Option<Duration>,
    /// The pause that is running, if any. One with a deadline is reported until
    /// an input read at the deadline or later arrives, because nothing is
    /// recorded before that.
    pub paused: Option<Paused>,
    /// The span that is still open. `None` when nothing is being recorded: not
    /// started, finished, paused, just forgotten, or the latest input was
    /// withheld.
    pub current: Option<Current>,
    /// The local date that `today_total` is of.
    pub date: Date,
    /// [`Today::total`] of that date.
    pub today_total: Duration,
}

/// The open span.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Current {
    /// Whether somebody is there.
    pub state: State,
    /// The application in front; `None` while locked or asleep.
    pub app: Option<App>,
    /// Its window title after the privacy filter.
    pub window_title: Option<String>,
    /// When the span began.
    pub since: UtcInstant,
    /// The offset from UTC of the recording zone at `since`, in seconds.
    pub since_offset_seconds: i32,
}

/// [`PresenceState`] as the commands report it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// In use.
    Active,
    /// No input for the idle threshold.
    Idle,
    /// The screen is locked.
    Locked,
    /// The computer is asleep.
    Asleep,
}

/// The recording line of `horarium status`: `recording`, or
/// `recording, but no input for N s` when the collector has gone silent.
/// Whole seconds, rounded down.
#[must_use]
pub fn recording_line(silent_for: Option<Duration>) -> String {
    match silent_for {
        Some(silent) => format!("recording, but no input for {} s", silent.as_secs()),
        None => "recording".to_owned(),
    }
}

/// `Some` when `recording` and the last snapshot or heartbeat is more than
/// [`SILENT_AFTER`] before `now`. A last input ahead of `now` is not silence:
/// the clock is behind the observation.
pub(crate) fn collector_silence(
    recording: bool,
    last_input: Option<UtcInstant>,
    now: UtcInstant,
) -> Option<Duration> {
    if !recording {
        return None;
    }
    let elapsed = now.duration_since(last_input?);
    if elapsed.is_negative() {
        return None;
    }
    let elapsed = elapsed.unsigned_abs();
    (elapsed > SILENT_AFTER).then_some(elapsed)
}

impl From<PresenceState> for State {
    fn from(state: PresenceState) -> Self {
        match state {
            PresenceState::Active => Self::Active,
            PresenceState::Idle => Self::Idle,
            PresenceState::Locked => Self::Locked,
            PresenceState::Asleep => Self::Asleep,
        }
    }
}

impl Recorder {
    /// The active time on the local date of `now`.
    ///
    /// Time belongs to the date its recording zone showed, whatever zone `now`
    /// is in, and a span across midnight is split there (architecture §7). The
    /// tail that is not released yet counts; if idleness is declared later, up
    /// to the idle threshold of it turns out not to have been active.
    ///
    /// # Errors
    ///
    /// What the store reports.
    pub fn today(&self, now: &Timestamp) -> Result<Today, StoreError> {
        let date = now.local_date();
        let spans = self.store.spans_overlapping(around(date))?;
        Ok(summarize(date, &spans))
    }

    /// The open span and the active total of the local date of `now`.
    ///
    /// # Errors
    ///
    /// As [`Recorder::today`].
    pub fn status(&self, now: &Timestamp) -> Result<Status, StoreError> {
        let today = self.today(now)?;
        let current = self.store.open_span().map(|open| {
            let since = open.since.instant();
            let (app, window_title) = open.content.map_or((None, None), |content| {
                (Some(content.app.into()), content.window_title)
            });
            Current {
                state: open.state.into(),
                app,
                window_title,
                since,
                since_offset_seconds: open.since.zone().offset_seconds_at(since),
            }
        });
        let due = self
            .last_input
            .filter(|last| !last.closes)
            .map(|last| last.at);
        Ok(Status {
            recording: self.recording,
            silent_for: collector_silence(self.recording, due, now.instant()),
            paused: self.paused,
            current,
            date: today.date,
            today_total: today.total,
        })
    }
}

/// A range that holds every instant that any zone shows with `date`: the UTC
/// day of `date` widened on both sides by the largest offset a zone can have
/// (jiff bounds offsets below 26 hours), so 76 hours in all.
pub(crate) fn around(date: Date) -> Interval {
    around_dates(date, date)
}

/// As [`around`] for every date from `first` to `last`, both included.
pub(crate) fn around_dates(first: Date, last: Date) -> Interval {
    let midnight = |date: Date| TimeZone::UTC.to_timestamp(DateTime::from(date));
    let reach = Duration::from_hours(26);
    let start = midnight(first)
        .ok()
        .and_then(|start| start.checked_sub(reach).ok())
        .unwrap_or(UtcInstant::MIN);
    let end = last
        .tomorrow()
        .and_then(midnight)
        .ok()
        .and_then(|end| end.checked_add(reach).ok())
        .unwrap_or(UtcInstant::MAX);
    Interval::new(start, end).expect("the start is not after the end")
}

pub(crate) fn summarize(date: Date, spans: &[RawSpan]) -> Today {
    // Keyed by bundle identifier and title; the spans come in time order, so
    // the last name wins.
    let mut rows: BTreeMap<(&str, Option<&str>), (&str, Duration)> = BTreeMap::new();
    for raw in spans {
        let (PresenceState::Active, Some(content)) = (raw.state, &raw.content) else {
            continue;
        };
        let duration: Duration = raw
            .span
            .split_at_midnights()
            .iter()
            .filter(|piece| piece.local_date() == date)
            .map(horarium_model::Span::duration)
            .sum();
        if duration.is_zero() {
            continue;
        }
        let key = (
            content.app.bundle_id.as_str(),
            content.window_title.as_deref(),
        );
        let row = rows.entry(key).or_default();
        row.0 = &content.app.name;
        row.1 += duration;
    }
    let mut rows: Vec<TodayRow> = rows
        .into_iter()
        .map(|((bundle_id, title), (name, duration))| TodayRow {
            app: App {
                bundle_id: bundle_id.to_owned(),
                name: name.to_owned(),
            },
            window_title: title.map(str::to_owned),
            duration,
        })
        .collect();
    // Stable, so equal durations stay in the order of the keys.
    rows.sort_by_key(|row| Reverse(row.duration));
    Today {
        date,
        total: rows.iter().map(|row| row.duration).sum(),
        rows,
    }
}
