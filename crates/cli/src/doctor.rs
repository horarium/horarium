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
            | StoreError::NewerSchema { .. }),
        ) => report.problem(&error.to_string())?,
        Err(error) => report.problem(&format!("cannot read the database: {error}"))?,
    }
    status_file(&mut report, database, now)?;
    Ok(report.code)
}

#[cfg(unix)]
fn permissions(report: &mut Report<'_>, database: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    // A missing database is reported by the read.
    let Ok(metadata) = fs::metadata(database) else {
        return Ok(());
    };
    let mode = metadata.permissions().mode() & 0o777;
    // No bit for group or others: `mode & 0o077 == 0`, in the form clippy's
    // `verbose_bit_mask` asks for.
    if mode.trailing_zeros() >= 6 {
        report.line(&format!("permissions: {mode:03o}, owner only"))
    } else {
        report.problem(&format!(
            "permissions: {mode:03o}, others can access the database"
        ))
    }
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
