//! The `horarium` command line tool: `status`, `today`, `doctor` and `mcp`.
//!
//! It reads the database without changing it, through `commands`, and learns the
//! app's state from the status file (ADR-0015). It never asks the system about a
//! permission: those belong to the app's process.
//!
//! Window titles, application names and everything else read from disk are
//! untrusted input (I8): [`printable`] runs on them before they are written.

mod doctor;
mod output;

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use horarium_commands::{StatusFile, StoreError, inspect, status_file_path};
use horarium_model::{Timestamp, UtcInstant, Zone};
use jiff::tz::TimeZone;

pub use horarium_commands::printable;

const USAGE: &str = "\
usage: horarium [--database PATH] <command>

commands:
  status          whether Horarium records, and what is in front
  today [--json]  active time of today by application and window title
  doctor          what is wrong when it does not record
  mcp             serve the record to an AI client over MCP, on standard input and
                  output; it only reads, and logs each call next to the database
";

/// The command did what was asked and found nothing wrong.
const OK: u8 = 0;
/// It could not, or `doctor` found a problem.
const PROBLEM: u8 = 1;
/// The arguments make no sense.
const USAGE_ERROR: u8 = 2;

#[derive(Clone, Copy)]
enum Command {
    Status,
    Today { json: bool },
    Doctor,
    Mcp,
}

/// Runs one command and returns the exit code. `home` is the user's home
/// directory, which holds the default database.
pub fn run(
    args: &[OsString],
    home: Option<&OsStr>,
    now: &Timestamp,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let Some((command, database)) = parse(args) else {
        // Nothing can be done about a failing standard error.
        let _ = err.write_all(USAGE.as_bytes());
        return USAGE_ERROR;
    };
    let Some(database) = database.or_else(|| home.map(default_database)) else {
        let _ = writeln!(err, "horarium: HOME is not set; pass --database");
        return PROBLEM;
    };
    if matches!(command, Command::Mcp) {
        return mcp(database, err);
    }
    let result = match command {
        Command::Status => status(&database, now, out),
        Command::Today { json } => today(&database, now, json, out),
        Command::Doctor => doctor::report(&database, now, out),
        Command::Mcp => unreachable!("served above"),
    };
    match result.and_then(|code| match out.flush() {
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => Err(error.into()),
        _ => Ok(code),
    }) {
        Ok(code) => code,
        // The reader of a pipe has seen enough.
        Err(Failure::Output(error)) if error.kind() == io::ErrorKind::BrokenPipe => OK,
        Err(failure) => {
            let message = match failure {
                Failure::Store(error) => error.to_string(),
                Failure::Output(error) => format!("cannot write the output: {error}"),
            };
            let _ = writeln!(err, "horarium: {}", printable(&message));
            PROBLEM
        }
    }
}

fn parse(args: &[OsString]) -> Option<(Command, Option<PathBuf>)> {
    let mut command = None;
    let mut database = None;
    let mut json = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.to_str()? {
            "--database" if database.is_none() => database = Some(PathBuf::from(args.next()?)),
            "--json" => json = true,
            "status" if command.is_none() => command = Some(Command::Status),
            "today" if command.is_none() => command = Some(Command::Today { json: false }),
            "doctor" if command.is_none() => command = Some(Command::Doctor),
            "mcp" if command.is_none() => command = Some(Command::Mcp),
            _ => return None,
        }
    }
    let command = match command? {
        Command::Today { .. } => Command::Today { json },
        _ if json => return None,
        other => other,
    };
    Some((command, database))
}

/// Where the app keeps the database (architecture §7).
fn default_database(home: &OsStr) -> PathBuf {
    Path::new(home).join("Library/Application Support/Horarium/horarium.db")
}

enum Failure {
    Store(StoreError),
    Output(io::Error),
}

impl From<StoreError> for Failure {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Output(error)
    }
}

fn status(database: &Path, now: &Timestamp, out: &mut dyn Write) -> Result<u8, Failure> {
    let inspection = inspect(database, now)?;
    let file = StatusFile::read(&status_file_path(database));
    output::status(&inspection.status(now, &file), &file, now, out)?;
    Ok(OK)
}

fn today(database: &Path, now: &Timestamp, json: bool, out: &mut dyn Write) -> Result<u8, Failure> {
    let today = output::cleaned(inspect(database, now)?.today);
    if json {
        serde_json::to_writer_pretty(&mut *out, &today).map_err(io::Error::from)?;
        writeln!(out)?;
    } else {
        output::today(&today, out)?;
    }
    Ok(OK)
}

/// `horarium mcp`: the standard output belongs to the protocol, so only
/// `err` is written to.
fn mcp(database: PathBuf, err: &mut dyn Write) -> u8 {
    let config = horarium_mcp::Config {
        database,
        clock: std::sync::Arc::new(system_now),
    };
    match horarium_mcp::run_stdio(config) {
        Ok(()) => OK,
        Err(error) => {
            let _ = writeln!(err, "horarium: {}", printable(&error.to_string()));
            PROBLEM
        }
    }
}

/// The system time in the system's zone; a fixed offset if the zone has no name
/// that the bundled database knows.
///
/// # Panics
///
/// If the system's offset is outside the supported range.
#[must_use]
pub fn system_now() -> Timestamp {
    let instant = UtcInstant::now();
    let system = TimeZone::system();
    let zone = system
        .iana_name()
        .and_then(|name| Zone::iana(name).ok())
        .or_else(|| Zone::fixed(system.to_offset(instant).seconds()).ok())
        .expect("a system offset is within the supported range");
    Timestamp::new(instant, zone)
}
