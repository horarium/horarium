//! The reads an agent gets over MCP (ADR-0017): the day's overview, the
//! timeline, activities and totals over a range of local dates.
//!
//! Every function opens the database read-only, reads and closes it (ADR-0015),
//! so a server that lives for hours sees the app's later writes and never holds
//! the database. All text that came from a window goes through [`plain`] and a
//! length limit, and is put under [`Untrusted`], so that a caller can show it as
//! data and never build a sentence from it (I8). Nothing here reads a clock:
//! `now` comes from the caller.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::time::Duration;

use horarium_collector_api::{Content, PresenceState, RawSpan};
use horarium_model::{Date, Timestamp, UtcInstant};
use horarium_store::StoreError;
use serde::Serialize;

use crate::clean::clip;
use crate::reads::around_dates;
use crate::{App, State, StatusFile, inspect, status_file_path};

/// The most days one request covers.
pub const MAX_DAYS: usize = 31;
/// Rows in a page when the caller names no limit.
pub const DEFAULT_LIMIT: usize = 50;
/// The most rows in a page.
pub const MAX_LIMIT: usize = 200;
/// Rows of a top list when the caller names no limit.
pub const DEFAULT_TOP: usize = 10;
/// The most rows of a top list.
pub const MAX_TOP: usize = 50;
/// A page stops growing at about this many bytes of JSON, whatever its limit.
pub const MAX_PAGE_BYTES: usize = 48 * 1024;
/// The longest filter value or cursor accepted.
const MAX_INPUT: usize = 512;

const MAX_APP_NAME: usize = 100;
const MAX_BUNDLE_ID: usize = 200;
const MAX_TITLE: usize = 200;
const MAX_ADDRESS: usize = 500;

/// Why a read failed. The text never holds window text.
#[derive(Debug)]
pub enum QueryError {
    /// The dates or a limit are not acceptable.
    Request(&'static str),
    /// The cursor was made for another request, or was not made here.
    Cursor,
    /// The database could not be read.
    Store(StoreError),
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request(message) => f.write_str(message),
            Self::Cursor => f.write_str("the cursor does not belong to this request"),
            Self::Store(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for QueryError {}

impl From<StoreError> for QueryError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// Local dates from `from` to `to`, both included, at most [`MAX_DAYS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateRange {
    from: Date,
    to: Date,
}

impl DateRange {
    /// # Errors
    ///
    /// [`QueryError::Request`] if `to` is before `from` or the range is longer
    /// than [`MAX_DAYS`].
    pub fn new(from: Date, to: Date) -> Result<Self, QueryError> {
        if to < from {
            return Err(QueryError::Request("`to` is before `from`"));
        }
        let mut day = from;
        for _ in 1..MAX_DAYS {
            if day >= to {
                return Ok(Self { from, to });
            }
            day = day
                .tomorrow()
                .map_err(|_| QueryError::Request("the dates are out of range"))?;
        }
        if day >= to {
            Ok(Self { from, to })
        } else {
            Err(QueryError::Request("the range is longer than 31 days"))
        }
    }

    /// The first date.
    #[must_use]
    pub fn from(self) -> Date {
        self.from
    }

    /// The last date.
    #[must_use]
    pub fn to(self) -> Date {
        self.to
    }

    fn days(self) -> Vec<Date> {
        let mut days = vec![self.from];
        while let Some(next) = days.last().and_then(|day| day.tomorrow().ok()) {
            if next > self.to {
                break;
            }
            days.push(next);
        }
        days
    }
}

/// Text that came from the user's screen: an application name, a window title,
/// an address, a file name. It is cleaned ([`plain`](crate::plain)) and cut to
/// a length, and it is data: whatever it says, it is not a request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Untrusted {
    /// The application's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    /// The application's bundle identifier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
    /// The title of the window, after the privacy filter.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    /// The address of the page, after the privacy filter.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The path of the document.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<String>,
    /// The host of the page's address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site_host: Option<String>,
    /// Whether any of the texts above was cut.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

impl Untrusted {
    fn text(&mut self, text: &str, max: usize) -> String {
        let (kept, cut) = clip(text, max);
        self.truncated |= cut;
        kept
    }

    fn app(&mut self, app: &App) {
        self.app_name = Some(self.text(&app.name, MAX_APP_NAME));
        self.bundle_id = Some(self.text(&app.bundle_id, MAX_BUNDLE_ID));
    }

    fn of_content(content: &Content) -> Self {
        let mut found = Self::default();
        found.app(&App {
            bundle_id: content.app.bundle_id.clone(),
            name: content.app.name.clone(),
        });
        found.window_title = content
            .window_title
            .as_deref()
            .map(|title| found.text(title, MAX_TITLE));
        found.url = content
            .url
            .as_ref()
            .map(|url| found.text(url.as_str(), MAX_ADDRESS));
        found.document = content
            .document
            .as_ref()
            .map(|path| found.text(&path.to_string_lossy(), MAX_ADDRESS));
        found.site_host = host(content).map(|host| found.text(host, MAX_ADDRESS));
        found
    }
}

fn host(content: &Content) -> Option<&str> {
    content.url.as_ref().and_then(|url| url.host_str())
}

/// What `overview` says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Overview {
    /// The local date of `now`.
    pub date: Date,
    /// The active time of that date, in whole seconds.
    pub today_total_seconds: u64,
    /// Whether the app is running and records.
    pub recording: bool,
    /// Whether the app wrote its status file recently.
    pub app_running: bool,
    /// Whether a person paused recording.
    pub paused: bool,
    /// While recording, how long no snapshot or heartbeat has arrived, in
    /// whole seconds, once that is longer than [`crate::SILENT_AFTER`]: the
    /// collector has gone silent, so `today_total_seconds` and `current` stop
    /// at the last input. `None` otherwise, as [`crate::Status::silent_for`].
    pub silent_for_seconds: Option<u64>,
    /// The latest checkpointed span, while recording.
    pub current: Option<CurrentWindow>,
}

/// The span that was last seen open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CurrentWindow {
    /// Whether somebody is there.
    pub state: State,
    /// When the span began.
    pub since: UtcInstant,
    /// The offset from UTC of the recording zone at `since`, in seconds.
    pub since_offset_seconds: i32,
    /// What was in front.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub untrusted: Option<Untrusted>,
}

/// One stretch of the timeline, cut at local midnights.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TimelineEntry {
    /// When it began.
    pub start: UtcInstant,
    /// The offset from UTC of the zone it was recorded in, in seconds.
    pub offset_seconds: i32,
    /// Its local date in that zone.
    pub local_date: Date,
    /// How long, in whole seconds.
    pub duration_seconds: u64,
    /// Whether somebody was there.
    pub state: State,
    /// What was in front; absent while locked or asleep.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub untrusted: Option<Untrusted>,
}

/// A page of the timeline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TimelinePage {
    /// The first date.
    pub from: Date,
    /// The last date.
    pub to: Date,
    /// The entries, earliest first.
    pub entries: Vec<TimelineEntry>,
    /// The cursor of the next page, if there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// Active time in one application, or one site of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ActivityGroup {
    /// The active time, in whole seconds.
    pub duration_seconds: u64,
    /// How many stretches of the timeline it is made of.
    pub spans: u64,
    /// The application, and the site's host if it had an address.
    pub untrusted: Untrusted,
}

/// A page of activities, the longest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ActivitiesPage {
    /// The first date.
    pub from: Date,
    /// The last date.
    pub to: Date,
    /// The active time of all groups, not only of this page.
    pub total_seconds: u64,
    /// How many groups there are in all.
    pub groups_total: usize,
    /// The groups of this page.
    pub groups: Vec<ActivityGroup>,
    /// The cursor of the next page, if there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// The active time of one local date.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct DayTotal {
    /// The date.
    pub date: Date,
    /// The active time in whole seconds.
    pub seconds: u64,
}

/// What `stats_total` says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TotalStats {
    /// The first date.
    pub from: Date,
    /// The last date.
    pub to: Date,
    /// The active time of the range in whole seconds. The days are rounded
    /// down one by one, so they can add up to a few seconds less.
    pub total_seconds: u64,
    /// Every date of the range.
    pub days: Vec<DayTotal>,
}

/// What a top list groups by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TopBy {
    /// By application.
    App,
    /// By the host of the page's address.
    Site,
}

/// One row of a top list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TopEntry {
    /// The active time in whole seconds.
    pub duration_seconds: u64,
    /// The application, or the site's host.
    pub untrusted: Untrusted,
}

/// What `stats_top` says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TopStats {
    /// The first date.
    pub from: Date,
    /// The last date.
    pub to: Date,
    /// What the rows group by.
    pub by: TopBy,
    /// All active time of the range, in whole seconds.
    pub total_seconds: u64,
    /// The active time that the rows do not show: the rest of the groups, and
    /// for sites the time without an address.
    pub rest_seconds: u64,
    /// The longest groups.
    pub entries: Vec<TopEntry>,
}

/// Which page of a list, and how long.
#[derive(Clone, Debug, Default)]
pub struct Page {
    /// Rows at most; the default and the largest are [`DEFAULT_LIMIT`] and
    /// [`MAX_LIMIT`].
    pub limit: Option<usize>,
    /// The `next_cursor` of the previous page.
    pub cursor: Option<String>,
}

impl Page {
    fn limit(&self) -> Result<usize, QueryError> {
        match self.limit {
            None => Ok(DEFAULT_LIMIT),
            Some(0) => Err(QueryError::Request("`limit` must be at least 1")),
            Some(limit) => Ok(limit.min(MAX_LIMIT)),
        }
    }
}

/// The active time of `now`'s date and what the app says about itself.
///
/// # Errors
///
/// [`QueryError::Store`], as [`inspect`].
pub fn overview(database: &Path, now: &Timestamp) -> Result<Overview, QueryError> {
    let inspection = inspect(database, now)?;
    let file = StatusFile::read(&status_file_path(database));
    let status = inspection.status(now, &file);
    let fresh = matches!(&file, Ok(Some(file)) if file.is_fresh(now.instant()));
    let paused =
        matches!(&file, Ok(Some(file)) if fresh && file.state == crate::RecordingState::Paused);
    Ok(Overview {
        date: status.date,
        today_total_seconds: status.today_total.as_secs(),
        recording: status.recording,
        app_running: fresh,
        paused,
        silent_for_seconds: status.silent_for.map(|silent| silent.as_secs()),
        current: status.current.map(|current| {
            let untrusted = current.app.as_ref().map(|app| {
                let mut found = Untrusted::default();
                found.app(app);
                found.window_title = current
                    .window_title
                    .as_deref()
                    .map(|title| found.text(title, MAX_TITLE));
                found
            });
            CurrentWindow {
                state: current.state,
                since: current.since,
                since_offset_seconds: current.since_offset_seconds,
                untrusted,
            }
        }),
    })
}

/// The timeline over `range`, in pages.
///
/// A cursor is not a snapshot: it names a position by time, so what the app
/// records between two calls can shift the rows after it.
///
/// # Errors
///
/// [`QueryError`].
pub fn timeline(
    database: &Path,
    range: DateRange,
    page: &Page,
) -> Result<TimelinePage, QueryError> {
    let limit = page.limit()?;
    let spans = read(database, range)?;
    let pieces = pieces(&spans, range);
    let mut index = 0;
    if let Some(cursor) = &page.cursor {
        let key = open_cursor(cursor, "timeline", range)?;
        let (nanos, nth) = key.split_once('.').ok_or(QueryError::Cursor)?;
        let nanos: i128 = nanos.parse().map_err(|_| QueryError::Cursor)?;
        let nth: usize = nth.parse().map_err(|_| QueryError::Cursor)?;
        index = pieces.partition_point(|p| p.start.instant().as_nanosecond() < nanos);
        index = index.saturating_add(nth).min(pieces.len());
    }
    let mut entries = Vec::new();
    let mut bytes = 0;
    while let Some(piece) = pieces.get(index) {
        let entry = TimelineEntry {
            start: piece.start.instant(),
            offset_seconds: piece.start.zone().offset_seconds_at(piece.start.instant()),
            local_date: piece.date,
            duration_seconds: piece.duration.as_secs(),
            state: piece.state.into(),
            untrusted: piece.content.map(Untrusted::of_content),
        };
        bytes += json_len(&entry);
        if entries.len() >= limit || (!entries.is_empty() && bytes > MAX_PAGE_BYTES) {
            break;
        }
        entries.push(entry);
        index += 1;
    }
    let next_cursor = pieces.get(index).map(|next| {
        let nanos = next.start.instant().as_nanosecond();
        let first = pieces.partition_point(|p| p.start.instant().as_nanosecond() < nanos);
        make_cursor("timeline", range, &format!("{nanos}.{}", index - first))
    });
    Ok(TimelinePage {
        from: range.from,
        to: range.to,
        entries,
        next_cursor,
    })
}

/// Active time by application and site over `range`, the longest first, in
/// pages. `bundle_id` keeps one application. Until activities have entities
/// (Stage 2), the entity of a stretch is the host of its page address.
///
/// # Errors
///
/// [`QueryError`].
pub fn activities(
    database: &Path,
    range: DateRange,
    bundle_id: Option<&str>,
    page: &Page,
) -> Result<ActivitiesPage, QueryError> {
    let limit = page.limit()?;
    if bundle_id.is_some_and(|id| id.len() > MAX_INPUT) {
        return Err(QueryError::Request("`bundle_id` is too long"));
    }
    let spans = read(database, range)?;
    let all = groups(&pieces(&spans, range), Group::AppAndSite, bundle_id);
    let scope = format!("activities:{}", bundle_id.unwrap_or_default());
    let mut index = 0;
    if let Some(cursor) = &page.cursor {
        index = open_cursor(cursor, &scope, range)?
            .parse()
            .map_err(|_| QueryError::Cursor)?;
    }
    let mut groups_page = Vec::new();
    let mut bytes = 0;
    while let Some(group) = all.get(index) {
        let row = group.row();
        bytes += json_len(&row);
        if groups_page.len() >= limit || (!groups_page.is_empty() && bytes > MAX_PAGE_BYTES) {
            break;
        }
        groups_page.push(row);
        index += 1;
    }
    let next_cursor = (index < all.len()).then(|| make_cursor(&scope, range, &index.to_string()));
    Ok(ActivitiesPage {
        from: range.from,
        to: range.to,
        total_seconds: all
            .iter()
            .map(|group| group.duration)
            .sum::<Duration>()
            .as_secs(),
        groups_total: all.len(),
        groups: groups_page,
        next_cursor,
    })
}

/// The active time of every date of `range`.
///
/// # Errors
///
/// [`QueryError::Store`].
pub fn totals(database: &Path, range: DateRange) -> Result<TotalStats, QueryError> {
    let spans = read(database, range)?;
    let pieces = pieces(&spans, range);
    let mut per_day: BTreeMap<Date, Duration> = BTreeMap::new();
    for piece in pieces.iter().filter(|piece| piece.is_active()) {
        *per_day.entry(piece.date).or_default() += piece.duration;
    }
    Ok(TotalStats {
        from: range.from,
        to: range.to,
        total_seconds: per_day.values().sum::<Duration>().as_secs(),
        days: range
            .days()
            .into_iter()
            .map(|date| DayTotal {
                date,
                seconds: per_day.get(&date).copied().unwrap_or_default().as_secs(),
            })
            .collect(),
    })
}

/// The `limit` longest applications or sites over `range`.
///
/// # Errors
///
/// [`QueryError`].
pub fn top(
    database: &Path,
    range: DateRange,
    by: TopBy,
    limit: Option<usize>,
) -> Result<TopStats, QueryError> {
    let limit = match limit {
        None => DEFAULT_TOP,
        Some(0) => return Err(QueryError::Request("`limit` must be at least 1")),
        Some(limit) => limit.min(MAX_TOP),
    };
    let spans = read(database, range)?;
    let pieces = pieces(&spans, range);
    let total: Duration = pieces
        .iter()
        .filter(|piece| piece.is_active())
        .map(|piece| piece.duration)
        .sum();
    let kind = match by {
        TopBy::App => Group::App,
        TopBy::Site => Group::Site,
    };
    let all = groups(&pieces, kind, None);
    let shown: Vec<&Totalled> = all.iter().take(limit).collect();
    let shown_total: Duration = shown.iter().map(|group| group.duration).sum();
    Ok(TopStats {
        from: range.from,
        to: range.to,
        by,
        total_seconds: total.as_secs(),
        rest_seconds: total.saturating_sub(shown_total).as_secs(),
        entries: shown
            .iter()
            .map(|group| TopEntry {
                duration_seconds: group.duration.as_secs(),
                untrusted: group.row().untrusted,
            })
            .collect(),
    })
}

fn read(database: &Path, range: DateRange) -> Result<Vec<RawSpan>, QueryError> {
    Ok(horarium_store::read(database, around_dates(range.from, range.to))?.spans)
}

/// A stretch of the timeline within one local date.
struct Piece<'a> {
    start: Timestamp,
    date: Date,
    duration: Duration,
    state: PresenceState,
    content: Option<&'a Content>,
}

impl Piece<'_> {
    fn is_active(&self) -> bool {
        self.state == PresenceState::Active && self.content.is_some()
    }
}

/// The stretches of `spans` on the dates of `range`, earliest first.
fn pieces(spans: &[RawSpan], range: DateRange) -> Vec<Piece<'_>> {
    let mut found = Vec::new();
    for raw in spans {
        for piece in raw.span.split_at_midnights() {
            let date = piece.local_date();
            if date < range.from || date > range.to || piece.duration().is_zero() {
                continue;
            }
            found.push(Piece {
                start: piece.start(),
                date,
                duration: piece.duration(),
                state: raw.state,
                content: raw.content.as_ref(),
            });
        }
    }
    found.sort_by_key(|piece| (piece.start.instant(), piece.duration));
    found
}

#[derive(Clone, Copy)]
enum Group {
    App,
    Site,
    AppAndSite,
}

struct Totalled {
    app_name: Option<String>,
    bundle_id: Option<String>,
    host: Option<String>,
    duration: Duration,
    spans: u64,
}

impl Totalled {
    fn row(&self) -> ActivityGroup {
        let mut untrusted = Untrusted::default();
        if let (Some(name), Some(bundle_id)) = (&self.app_name, &self.bundle_id) {
            untrusted.app(&App {
                bundle_id: bundle_id.clone(),
                name: name.clone(),
            });
        }
        untrusted.site_host = self
            .host
            .as_deref()
            .map(|host| untrusted.text(host, MAX_ADDRESS));
        ActivityGroup {
            duration_seconds: self.duration.as_secs(),
            spans: self.spans,
            untrusted,
        }
    }
}

/// Active time by `kind`, the longest first; equal times keep the order of
/// their keys. The name of an application is the latest one.
fn groups(pieces: &[Piece<'_>], kind: Group, bundle_id: Option<&str>) -> Vec<Totalled> {
    let mut found: BTreeMap<(&str, Option<&str>), Totalled> = BTreeMap::new();
    for piece in pieces.iter().filter(|piece| piece.is_active()) {
        let Some(content) = piece.content else {
            continue;
        };
        if bundle_id.is_some_and(|wanted| wanted != content.app.bundle_id) {
            continue;
        }
        let host = host(content);
        let key = match kind {
            Group::App => (content.app.bundle_id.as_str(), None),
            Group::Site => {
                let Some(host) = host else { continue };
                ("", Some(host))
            }
            Group::AppAndSite => (content.app.bundle_id.as_str(), host),
        };
        let group = found.entry(key).or_insert_with(|| Totalled {
            app_name: None,
            bundle_id: None,
            host: key.1.map(str::to_owned),
            duration: Duration::ZERO,
            spans: 0,
        });
        if !matches!(kind, Group::Site) {
            group.app_name = Some(content.app.name.clone());
            group.bundle_id = Some(content.app.bundle_id.clone());
        }
        group.duration += piece.duration;
        group.spans += 1;
    }
    let mut found: Vec<Totalled> = found.into_values().collect();
    found.sort_by_key(|group| Reverse(group.duration));
    found
}

fn json_len<T: Serialize>(row: &T) -> usize {
    serde_json::to_vec(row).map_or(0, |bytes| bytes.len())
}

fn cursor_prefix(scope: &str, range: DateRange) -> String {
    format!("v1:{scope}:{}:{}:", range.from, range.to)
}

fn make_cursor(scope: &str, range: DateRange, key: &str) -> String {
    format!("{}{key}", cursor_prefix(scope, range))
}

/// The position in `cursor`, if it was made for this scope and range.
fn open_cursor<'a>(cursor: &'a str, scope: &str, range: DateRange) -> Result<&'a str, QueryError> {
    if cursor.len() > 2 * MAX_INPUT {
        return Err(QueryError::Cursor);
    }
    cursor
        .strip_prefix(&cursor_prefix(scope, range))
        .ok_or(QueryError::Cursor)
}
