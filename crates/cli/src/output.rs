//! What `status` and `today` print.

use std::io::{self, Write};
use std::time::Duration;

use horarium_commands::{
    RecordingState, State, Status, StatusFile, StatusFileError, Today, printable, recording_line,
};
use horarium_model::Timestamp;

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
    writeln!(out, "today {}: {}", status.date, clock(status.today_total))?;
    // Only a file the app wrote recently says what it records now.
    if let Ok(Some(file)) = file
        && file.is_fresh(now.instant())
        && let Some(line) = records_private_line(&file.records_private)
    {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

/// What `status` and `doctor` print for the browsers whose private windows are
/// recorded (ADR-0021); nothing when there are none.
pub(crate) fn records_private_line(browsers: &[String]) -> Option<String> {
    (!browsers.is_empty()).then(|| {
        let names: Vec<_> = browsers.iter().map(|id| printable(id)).collect();
        format!("records private windows of: {}", names.join(", "))
    })
}
