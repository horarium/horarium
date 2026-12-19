//! Raw spans as rows.

use std::path::{Path, PathBuf};

use horarium_collector_api::{AppRef, Content, PresenceState, RawSpan, Signals, Timeline, Url};
use horarium_model::{Interval, Span, Timestamp, UtcInstant, Zone, union};
use rusqlite::{Connection, OptionalExtension as _, Row, Rows, params};

use crate::StoreError;

/// The `source` of spans recorded by this computer's collector. Spans of one
/// source do not overlap.
const SOURCE: &str = "collector";

/// `time` as stored, or `None` if it does not fit.
pub(crate) fn nanoseconds(time: UtcInstant) -> Option<i64> {
    i64::try_from(time.as_nanosecond()).ok()
}

/// Whether both ends of `raw` can be stored.
pub(crate) fn storable(raw: &RawSpan) -> bool {
    nanoseconds(raw.span.start().instant()).is_some() && nanoseconds(raw.span.end()).is_some()
}

fn instant(nanoseconds: i64) -> Result<UtcInstant, StoreError> {
    UtcInstant::from_nanosecond(nanoseconds.into()).map_err(|_| StoreError::corrupt("time"))
}

fn state_name(state: PresenceState) -> &'static str {
    match state {
        PresenceState::Active => "active",
        PresenceState::Idle => "idle",
        PresenceState::Locked => "locked",
        PresenceState::Asleep => "asleep",
    }
}

fn state(name: &str) -> Result<PresenceState, StoreError> {
    match name {
        "active" => Ok(PresenceState::Active),
        "idle" => Ok(PresenceState::Idle),
        "locked" => Ok(PresenceState::Locked),
        "asleep" => Ok(PresenceState::Asleep),
        _ => Err(StoreError::corrupt("state")),
    }
}

/// The bytes of a path. On Unix they are kept exactly, UTF-8 or not.
#[cfg(unix)]
fn path_bytes(path: &Path) -> Vec<u8> {
    std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str()).to_vec()
}

#[cfg(unix)]
fn path_from(bytes: Vec<u8>) -> PathBuf {
    <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(bytes).into()
}

#[cfg(not(unix))]
fn path_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().into_owned().into_bytes()
}

#[cfg(not(unix))]
fn path_from(bytes: Vec<u8>) -> PathBuf {
    String::from_utf8_lossy(&bytes).into_owned().into()
}

fn app_id(connection: &Connection, app: &AppRef) -> Result<i64, StoreError> {
    // A renamed application gets a new row: updating the name would change
    // what released spans say (I2).
    connection
        .prepare_cached("INSERT OR IGNORE INTO app (bundle_id, name) VALUES (?1, ?2)")?
        .execute([&app.bundle_id, &app.name])?;
    Ok(connection
        .prepare_cached("SELECT id FROM app WHERE bundle_id = ?1 AND name = ?2")?
        .query_row([&app.bundle_id, &app.name], |row| row.get(0))?)
}

pub(crate) fn insert(
    connection: &Connection,
    raw: &RawSpan,
    released: bool,
) -> Result<(), StoreError> {
    let start = nanoseconds(raw.span.start().instant()).ok_or(StoreError::TimeOutOfRange)?;
    let end = nanoseconds(raw.span.end()).ok_or(StoreError::TimeOutOfRange)?;
    let zone = raw.span.zone();
    let name = zone.iana_name();
    let offset = name
        .is_none()
        .then(|| zone.offset_seconds_at(raw.span.start().instant()));
    let content = raw.content.as_ref();
    let app = content.map(|c| app_id(connection, &c.app)).transpose()?;
    connection
        .prepare_cached(
            "INSERT INTO raw_span (source, start_ns, end_ns, zone_name, offset_seconds, state,
                 app_id, title, url, path, call, fullscreen_video, released, timeline,
                 method_field)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        )?
        .execute(params![
            SOURCE,
            start,
            end,
            name,
            offset,
            state_name(raw.state),
            app,
            content.and_then(|c| c.window_title.as_deref()),
            content.and_then(|c| c.url.as_ref()).map(Url::as_str),
            content.and_then(|c| c.document.as_deref()).map(path_bytes),
            content.map(|c| c.signals.call),
            content.map(|c| c.signals.fullscreen_video),
            released,
            raw.timeline.number(),
            content.and_then(|c| c.method_field.as_deref()),
        ])?;
    Ok(())
}

fn span(row: &Row<'_>) -> Result<RawSpan, StoreError> {
    let zone = match row.get::<_, Option<String>>("zone_name")? {
        Some(name) => Zone::iana(&name),
        None => Zone::fixed(row.get("offset_seconds")?),
    }
    .map_err(|_| StoreError::corrupt("zone"))?;
    let start = Timestamp::new(instant(row.get("start_ns")?)?, zone);
    let span =
        Span::new(start, instant(row.get("end_ns")?)?).map_err(|_| StoreError::corrupt("time"))?;
    let content = match row.get::<_, Option<String>>("bundle_id")? {
        None => None,
        Some(bundle_id) => Some(Content {
            app: AppRef {
                bundle_id,
                name: row.get("name")?,
            },
            window_title: row.get("title")?,
            document: row.get::<_, Option<Vec<u8>>>("path")?.map(path_from),
            url: row
                .get::<_, Option<String>>("url")?
                .map(|text| Url::parse(&text))
                .transpose()
                .map_err(|_| StoreError::corrupt("url"))?,
            method_field: row.get("method_field")?,
            signals: Signals {
                call: row.get("call")?,
                fullscreen_video: row.get("fullscreen_video")?,
            },
        }),
    };
    Ok(RawSpan {
        span,
        state: state(&row.get::<_, String>("state")?)?,
        content,
        timeline: Timeline::new(row.get("timeline")?),
    })
}

/// The columns `span` reads. They are listed, not `*`, because `raw_span` and
/// `app` both have an `id`.
const SELECT: &str = "SELECT raw_span.id AS row_id, source, start_ns, end_ns, zone_name,
        offset_seconds, state, title, url, path, call, fullscreen_video, released, timeline,
        method_field, bundle_id, name
    FROM raw_span LEFT JOIN app ON app.id = raw_span.app_id";

/// A stored span and whether it is released.
type Stored = (RawSpan, bool);

/// Whether the database holds more than one timeline, which is when what a
/// read shows differs from the rows (ADR-0016). Two lookups in the timeline
/// index, not a scan.
fn several_timelines(connection: &Connection) -> Result<bool, StoreError> {
    let several: Option<bool> = connection
        .prepare_cached(
            "SELECT (SELECT max(timeline) FROM raw_span) > (SELECT min(timeline) FROM raw_span)",
        )?
        .query_row([], |row| row.get(0))?;
    Ok(several.unwrap_or(false))
}

pub(crate) fn read(connection: &Connection, released: bool) -> Result<Vec<RawSpan>, StoreError> {
    let mut statement = connection.prepare_cached(&format!(
        "{SELECT} WHERE released = ?1 ORDER BY start_ns, source"
    ))?;
    let found = collect(statement.query([released])?)?;
    Ok(strip(
        resolve_around(connection, found)?
            .into_iter()
            .filter(|(_, r)| *r == released)
            .collect(),
    ))
}

pub(crate) fn overlapping(
    connection: &Connection,
    range: Interval,
) -> Result<Vec<RawSpan>, StoreError> {
    if range.is_empty() {
        return Ok(Vec::new());
    }
    let query = format!("{SELECT} WHERE end_ns > ?1 AND start_ns < ?2 ORDER BY start_ns, source");
    let found = collect(connection.prepare_cached(&query)?.query(bounds(range))?)?;
    Ok(strip(
        resolve_around(connection, found)?
            .into_iter()
            .filter(|(raw, _)| raw.span.interval().intersection(&range).is_some())
            .collect(),
    ))
}

/// `found` as a read shows it, with the pieces of every other row whose time
/// it reaches. A span of a higher timeline can cover time of `found` without
/// being in it, so this resolves over the rows of the time `found` spans, not
/// over the whole table. Callers keep the pieces they asked for.
fn resolve_around(connection: &Connection, found: Vec<Stored>) -> Result<Vec<Stored>, StoreError> {
    if found.is_empty() || !several_timelines(connection)? {
        return Ok(found);
    }
    let start = found
        .iter()
        .map(|(raw, _)| raw.span.start().instant())
        .min();
    let end = found.iter().map(|(raw, _)| raw.span.end()).max();
    let (Some(start), Some(end)) = (start, end) else {
        return Ok(Vec::new());
    };
    let query = format!("{SELECT} WHERE end_ns > ?1 AND start_ns < ?2 ORDER BY start_ns, source");
    let hull = Interval::new(start, end).map_err(|_| StoreError::corrupt("time"))?;
    let all = collect(connection.prepare_cached(&query)?.query(bounds(hull))?)?;
    Ok(resolve(all))
}

fn strip(stored: Vec<Stored>) -> Vec<RawSpan> {
    stored.into_iter().map(|(raw, _)| raw).collect()
}

fn collect(mut rows: Rows<'_>) -> Result<Vec<Stored>, StoreError> {
    let mut spans = Vec::new();
    while let Some(row) = rows.next()? {
        let stored = span(row).map_err(|error| match error {
            StoreError::Corrupt { row: None, column } => StoreError::Corrupt {
                row: row.get("row_id").ok(),
                column,
            },
            other => other,
        })?;
        spans.push((stored, row.get("released")?));
    }
    Ok(spans)
}

/// What a read shows (ADR-0016): where timelines cover the same instant, the
/// higher one counts, and a span of a lower one is cut to the time no higher
/// one covers, so that no time is counted twice. A span is split where a
/// higher timeline covers its middle. Rows are not changed.
fn resolve(stored: Vec<Stored>) -> Vec<Stored> {
    let mut timelines: Vec<Timeline> = stored.iter().map(|(raw, _)| raw.timeline).collect();
    timelines.sort_unstable();
    timelines.dedup();
    if timelines.len() < 2 {
        return stored;
    }
    let mut shown = Vec::with_capacity(stored.len());
    // The time covered by the timelines above the one being resolved.
    let mut covered: Vec<Interval> = Vec::new();
    for timeline in timelines.into_iter().rev() {
        let mine: Vec<&Stored> = stored
            .iter()
            .filter(|(raw, _)| raw.timeline == timeline)
            .collect();
        for (raw, released) in &mine {
            for piece in without(&raw.span, &covered) {
                shown.push((
                    RawSpan {
                        span: piece,
                        ..raw.clone()
                    },
                    *released,
                ));
            }
        }
        covered = union(
            covered
                .iter()
                .copied()
                .chain(mine.iter().map(|(raw, _)| raw.span.interval())),
        );
    }
    shown.sort_by_key(|(raw, _)| (raw.span.start().instant(), raw.timeline));
    shown
}

/// The parts of `span` outside `covered`, which is sorted and has no
/// overlapping ranges.
fn without(span: &Span, covered: &[Interval]) -> Vec<Span> {
    let whole = span.interval();
    let first = covered.partition_point(|c| c.end() <= whole.start());
    let mut pieces = Vec::new();
    let mut cursor = whole.start();
    for cut in covered[first..]
        .iter()
        .take_while(|c| c.start() < whole.end())
    {
        if cut.start() > cursor
            && let Ok(gap) = Interval::new(cursor, cut.start())
        {
            pieces.extend(span.clip(&gap));
        }
        cursor = cursor.max(cut.end());
    }
    if cursor < whole.end()
        && let Ok(gap) = Interval::new(cursor, whole.end())
    {
        pieces.extend(span.clip(&gap));
    }
    pieces
}

/// The timeline of the latest span and where it ends: where a restarted
/// coalescer resumes.
pub(crate) fn latest(
    connection: &Connection,
) -> Result<Option<(Timeline, UtcInstant)>, StoreError> {
    let latest: Option<(u32, i64)> = connection
        .query_row(
            "SELECT timeline, end_ns FROM raw_span WHERE source = ?1
             ORDER BY timeline DESC, start_ns DESC LIMIT 1",
            [SOURCE],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    latest
        .map(|(timeline, end)| Ok((Timeline::new(timeline), instant(end)?)))
        .transpose()
}

/// The ends of `range` as stored. One beyond what can be stored is beyond
/// every row.
fn bounds(range: Interval) -> [i64; 2] {
    [range.start(), range.end()].map(|time| {
        nanoseconds(time).unwrap_or(if time < UtcInstant::UNIX_EPOCH {
            i64::MIN
        } else {
            i64::MAX
        })
    })
}

/// Removes the time in `range` from every source. Run it in a transaction.
pub(crate) fn delete(connection: &Connection, range: Interval) -> Result<(), StoreError> {
    let bounds = bounds(range);
    // A span around the whole range: first copy the part after it, ...
    connection.execute(
        "INSERT INTO raw_span (source, start_ns, end_ns, zone_name, offset_seconds, state,
             app_id, title, url, path, call, fullscreen_video, released, timeline, method_field)
         SELECT source, ?2, end_ns, zone_name, offset_seconds, state,
             app_id, title, url, path, call, fullscreen_video, released, timeline, method_field
         FROM raw_span WHERE start_ns < ?1 AND end_ns > ?2",
        bounds,
    )?;
    connection.execute(
        "DELETE FROM raw_span WHERE start_ns >= ?1 AND end_ns <= ?2",
        bounds,
    )?;
    // ... then end every span that reaches into the range where it begins, ...
    connection.execute(
        "UPDATE raw_span SET end_ns = ?1 WHERE start_ns < ?1 AND end_ns > ?1",
        [bounds[0]],
    )?;
    // ... and start every span that reaches out of it where it ends.
    connection.execute(
        "UPDATE raw_span SET start_ns = ?2 WHERE start_ns >= ?1 AND start_ns < ?2",
        bounds,
    )?;
    prune_apps(connection)
}

/// Removes applications that no span refers to: their names are recorded data.
pub(crate) fn prune_apps(connection: &Connection) -> Result<(), StoreError> {
    connection
        .prepare_cached(
            "DELETE FROM app
             WHERE NOT EXISTS (SELECT 1 FROM raw_span WHERE raw_span.app_id = app.id)",
        )?
        .execute([])?;
    Ok(())
}
