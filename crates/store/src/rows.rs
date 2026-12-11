//! Raw spans as rows.

use std::path::{Path, PathBuf};

use horarium_collector_api::{AppRef, Content, PresenceState, RawSpan, Signals, Url};
use horarium_model::{Interval, Span, Timestamp, UtcInstant, Zone};
use rusqlite::{Connection, Row, Rows, params};

use crate::StoreError;

/// The `source` of spans recorded by this computer's collector. Spans of one
/// source do not overlap.
const SOURCE: &str = "collector";

/// `time` as stored, or `None` if it does not fit.
pub(crate) fn nanoseconds(time: UtcInstant) -> Option<i64> {
    i64::try_from(time.as_nanosecond()).ok()
}

fn instant(nanoseconds: i64) -> Result<UtcInstant, StoreError> {
    UtcInstant::from_nanosecond(nanoseconds.into()).map_err(|_| StoreError::Corrupt("time"))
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
        _ => Err(StoreError::Corrupt("state")),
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
                 app_id, title, url, path, call, fullscreen_video, released)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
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
        ])?;
    Ok(())
}

fn span(row: &Row<'_>) -> Result<RawSpan, StoreError> {
    let zone = match row.get::<_, Option<String>>("zone_name")? {
        Some(name) => Zone::iana(&name),
        None => Zone::fixed(row.get("offset_seconds")?),
    }
    .map_err(|_| StoreError::Corrupt("zone"))?;
    let start = Timestamp::new(instant(row.get("start_ns")?)?, zone);
    let span =
        Span::new(start, instant(row.get("end_ns")?)?).map_err(|_| StoreError::Corrupt("time"))?;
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
                .map_err(|_| StoreError::Corrupt("url"))?,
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
    })
}

pub(crate) fn read(connection: &Connection, released: bool) -> Result<Vec<RawSpan>, StoreError> {
    let mut statement = connection.prepare_cached(
        "SELECT * FROM raw_span LEFT JOIN app ON app.id = raw_span.app_id
         WHERE released = ?1 ORDER BY start_ns, source",
    )?;
    collect(statement.query([released])?)
}

pub(crate) fn overlapping(
    connection: &Connection,
    range: Interval,
) -> Result<Vec<RawSpan>, StoreError> {
    if range.is_empty() {
        return Ok(Vec::new());
    }
    let mut statement = connection.prepare_cached(
        "SELECT * FROM raw_span LEFT JOIN app ON app.id = raw_span.app_id
         WHERE end_ns > ?1 AND start_ns < ?2 ORDER BY start_ns, source",
    )?;
    collect(statement.query(bounds(range))?)
}

fn collect(mut rows: Rows<'_>) -> Result<Vec<RawSpan>, StoreError> {
    let mut spans = Vec::new();
    while let Some(row) = rows.next()? {
        spans.push(span(row)?);
    }
    Ok(spans)
}

pub(crate) fn latest_end(connection: &Connection) -> Result<Option<UtcInstant>, StoreError> {
    let end: Option<i64> = connection.query_row(
        "SELECT max(end_ns) FROM raw_span WHERE source = ?1",
        [SOURCE],
        |row| row.get(0),
    )?;
    end.map(instant).transpose()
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
             app_id, title, url, path, call, fullscreen_video, released)
         SELECT source, ?2, end_ns, zone_name, offset_seconds, state,
             app_id, title, url, path, call, fullscreen_video, released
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
