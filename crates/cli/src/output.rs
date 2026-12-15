//! What `status` and `today` print.

use std::io::{self, Write};
use std::time::Duration;

use horarium_commands::{
    RecordingState, State, Status, StatusFile, StatusFileError, Today, recording_line,
};
use horarium_model::Timestamp;

/// `text` without control characters and without the characters that reorder or
/// break a line (bidirectional marks, embeddings, overrides and isolates, and
/// the line and paragraph separators), so that untrusted text cannot drive the terminal (I8).
#[must_use]
pub fn printable(text: &str) -> String {
    text.chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{061C}'
                        | '\u{200E}'
                        | '\u{200F}'
                        | '\u{2028}'
                        | '\u{2029}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        .collect()
}

/// `today` with every text [`printable`].
pub(crate) fn cleaned(mut today: Today) -> Today {
    for row in &mut today.rows {
        row.app.bundle_id = printable(&row.app.bundle_id);
        row.app.name = printable(&row.app.name);
        row.window_title = row.window_title.as_deref().map(printable);
    }
    today
}

/// Hours, minutes and seconds.
pub(crate) fn clock(duration: Duration) -> String {
    let seconds = duration.as_secs();
    format!(
        "{}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

pub(crate) fn today(today: &Today, out: &mut dyn Write) -> io::Result<()> {
    writeln!(out, "{}  total {}", today.date, clock(today.total))?;
    if today.rows.is_empty() {
        return writeln!(out, "no active time recorded");
    }
    let width = today
        .rows
        .iter()
        .map(|row| row.app.name.chars().count())
        .fold("APPLICATION".len(), usize::max);
    writeln!(out, "{:>8}  {:width$}  TITLE", "TIME", "APPLICATION")?;
    for row in &today.rows {
        let line = format!(
            "{:>8}  {:width$}  {}",
            clock(row.duration),
            row.app.name,
            row.window_title.as_deref().unwrap_or_default()
        );
        writeln!(out, "{}", line.trim_end())?;
    }
    Ok(())
}

pub(crate) fn status(
    status: &Status,
    file: &Result<Option<StatusFile>, StatusFileError>,
    now: &Timestamp,
    out: &mut dyn Write,
) -> io::Result<()> {
    let state = match file {
        Ok(Some(file)) if file.is_fresh(now.instant()) => match file.state {
            RecordingState::Recording => recording_line(status.silent_for),
            RecordingState::Paused => "paused".to_owned(),
        },
        Ok(_) => "not recording: the app is not running or its status is stale".to_owned(),
        Err(_) => "unknown: the status file cannot be read (run `horarium doctor`)".to_owned(),
    };
    writeln!(out, "{state}")?;
    if let Some(current) = &status.current {
        let what = match (&current.app, current.state) {
            (Some(app), State::Idle) => format!("idle in {}", app.name),
            (Some(app), _) => app.name.clone(),
            (None, State::Asleep) => "asleep".to_owned(),
            (None, _) => "locked".to_owned(),
        };
        let title = current
            .window_title
            .as_deref()
            .map_or_default(|title| format!(": {title}"));
        writeln!(out, "now: {}", printable(&format!("{what}{title}")))?;
    }
    writeln!(out, "today {}: {}", status.date, clock(status.today_total))
}
