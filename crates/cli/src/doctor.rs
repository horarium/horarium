//! `doctor`: one line per thing that can be wrong, and a non-zero exit if any
//! is.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use horarium_commands::{Access, STALE_AFTER, StatusFile, StoreError, inspect, status_file_path};
use horarium_model::{Timestamp, UtcInstant};

use crate::output::clock;
use crate::{Failure, OK, PROBLEM};
use horarium_commands::printable;

/// The lines of the report; remembers whether one was a problem.
struct Report<'a> {
    out: &'a mut dyn Write,
    code: u8,
}

impl Report<'_> {
    fn line(&mut self, text: &str) -> io::Result<()> {
        match writeln!(self.out, "{}", printable(text)) {
            // The reader of a pipe has gone; the exit code must still tell
            // about the lines that follow.
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
            written => written,
        }
    }

    fn problem(&mut self, text: &str) -> io::Result<()> {
        self.code = PROBLEM;
        self.line(&format!("PROBLEM {text}"))
    }
}

pub(crate) fn report(database: &Path, now: &Timestamp, out: &mut dyn Write) -> Result<u8, Failure> {
    let mut report = Report { out, code: OK };
    report.line(&format!("database: {}", database.display()))?;
    permissions(&mut report, database)?;
    match inspect(database, now) {
        Ok(inspection) => {
            let schema = inspection.schema;
            report.line(&format!("schema: version {schema}, supported {schema}"))?;
            match inspection.newest_end {
                Some(end) => report.line(&format!("newest span: ended {}", ago(end, now)))?,
                None => report.line("newest span: none recorded yet")?,
            }
        }
        // Each of these names its own versions or what to do.
        Err(
            error @ (StoreError::Missing
            | StoreError::NoLogFiles
            | StoreError::OlderSchema { .. }
            | StoreError::NewerSchema { .. }
            | StoreError::DamagedSchema { .. }),
        ) => report.problem(&error.to_string())?,
        Err(error) => report.problem(&format!("cannot read the database: {error}"))?,
    }
    status_file(&mut report, database, now)?;
    Ok(report.code)
}

#[cfg(unix)]
fn permissions(report: &mut Report<'_>, database: &Path) -> io::Result<()> {
    // The main file always gets a line. `metadata` follows a link, so this
    // is the target's mode.
    file_mode(report, database, "the database", true)?;
    // `SQLite` puts `-wal` and `-shm` next to the target of a link, which is
    // also what the reader opens. A path that cannot be resolved (absent, a
    // dangling link, a loop, a directory we may not search) gives no place
    // to look for logs, so none are checked; the read then reports why the
    // database cannot be opened. A log that is absent (before the first
    // open, or after a copy) is the reader's concern, not a mode.
    let Ok(database) = fs::canonicalize(database) else {
        return Ok(());
    };
    for (suffix, what) in [
        ("-wal", "the database log (-wal)"),
        ("-shm", "the database log (-shm)"),
    ] {
        let path = with_suffix(&database, suffix);
        if matches!(path.try_exists(), Ok(true)) {
            file_mode(report, &path, what, false)?;
        }
    }
    Ok(())
}

/// Reports `path`'s mode. `report_owner_only` prints the healthy line; a log
/// that only the owner can read adds nothing. A file that cannot be stat-ed
/// is skipped: this report is about modes, and the read reports a database
/// that cannot be opened.
#[cfg(unix)]
fn file_mode(
    report: &mut Report<'_>,
    path: &Path,
    what: &str,
    report_owner_only: bool,
) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let Ok(metadata) = fs::metadata(path) else {
        return Ok(());
    };
    let mode = metadata.permissions().mode() & 0o777;
    // No bit for group or others: `mode & 0o077 == 0`, in the form clippy's
    // `verbose_bit_mask` asks for.
    if mode.trailing_zeros() >= 6 {
        if report_owner_only {
            report.line(&format!("permissions: {mode:03o}, owner only"))
        } else {
            Ok(())
        }
    } else {
        report.problem(&format!(
            "permissions: {mode:03o}, others can access {what}"
        ))
    }
}

/// `path` with `suffix` added to its file name, as `SQLite` names the logs.
#[cfg(unix)]
fn with_suffix(path: &Path, suffix: &str) -> std::path::PathBuf {
    let mut name = std::ffi::OsString::from(path);
    name.push(suffix);
    std::path::PathBuf::from(name)
}

#[cfg(not(unix))]
fn permissions(_: &mut Report<'_>, _: &Path) -> io::Result<()> {
    Ok(())
}

fn status_file(report: &mut Report<'_>, database: &Path, now: &Timestamp) -> io::Result<()> {
    let stale = format!(
        "app not running or stale (no status for {} seconds)",
        STALE_AFTER.as_secs()
    );
    let file = match StatusFile::read(&status_file_path(database)) {
        Ok(Some(file)) => file,
        Ok(None) => return report.problem(&format!("status file: missing; {stale}")),
        Err(error) => return report.problem(&error.to_string()),
    };
    let written = format!("status file: written {}", ago(file.written_at, now));
    if file.is_fresh(now.instant()) {
        report.line(&written)?;
    } else {
        report.problem(&format!("{written}; {stale}"))?;
    }
    report.line(&format!(
        "app: version {}, pid {}, {}",
        file.app_version,
        file.pid,
        match file.state {
            horarium_commands::RecordingState::Recording => "recording",
            horarium_commands::RecordingState::Paused => "paused",
        }
    ))?;
    match file.accessibility {
        Access::Granted => report.line("accessibility: granted")?,
        Access::Denied => report.problem(
            "accessibility: denied; allow Horarium in System Settings, \
             Privacy & Security, Accessibility",
        )?,
        Access::Unknown => report.line("accessibility: unknown")?,
    }
    // A browser a person refused is a choice, not a fault.
    for automation in &file.automation {
        let access = match automation.access {
            Access::Granted => "granted",
            Access::Denied => "denied",
            Access::Unknown => "unknown",
        };
        report.line(&format!(
            "automation {}: {access}, checked {}",
            automation.browser,
            ago(automation.checked_at, now)
        ))?;
    }
    // A file the app has stopped rewriting says nothing about what it records.
    if !file.is_fresh(now.instant()) {
        return Ok(());
    }
    if let Some(line) = crate::output::records_private_line(&file.records_private) {
        report.line(&line)?;
    }
    if !file.ax_field.is_empty() {
        report.line(&format!("ax_field: on for {}", file.ax_field.join(", ")))?;
    }
    for problem in &file.settings_problems {
        report.problem(&format!("settings: {problem}"))?;
    }
    Ok(())
}

/// How long before `now` `then` was.
fn ago(then: UtcInstant, now: &Timestamp) -> String {
    let elapsed = now.instant().duration_since(then);
    if elapsed.is_negative() {
        format!("{} in the future", clock(elapsed.unsigned_abs()))
    } else {
        format!("{} ago", clock(elapsed.unsigned_abs()))
    }
}
