//! Reading a database without owning it (ADR-0015).

use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::Path;
use std::time::Duration;

use horarium_collector_api::RawSpan;
use horarium_model::{Interval, UtcInstant};
use rusqlite::{Connection, OpenFlags};

use crate::{StoreError, files, migrate, rows};

/// What one [`read`] saw. All of it comes from one transaction.
#[derive(Debug)]
pub struct Reading {
    /// The schema version of the database, which is the supported one.
    pub schema: i64,
    /// As [`Store::spans_overlapping`](crate::Store::spans_overlapping).
    pub spans: Vec<RawSpan>,
    /// The latest span of the unreleased tail: what the recording `Store`
    /// last checkpointed as still open to change.
    pub tail: Option<RawSpan>,
    /// The end of the newest span, released or not.
    pub newest_end: Option<UtcInstant>,
}

/// Reads the database at `path`, whether or not a [`Store`](crate::Store) has it
/// open, and closes it before returning.
///
/// It takes no lock of the store, runs no migration, releases no tail, runs no
/// checkpoint and creates no file.
///
/// # Errors
///
/// [`StoreError::Missing`] without a database, [`StoreError::NoLogFiles`] if
/// reading would create a file, [`StoreError::OlderSchema`] or
/// [`StoreError::NewerSchema`] for another schema,
/// [`StoreError::DamagedSchema`] when the schema version is negative, and
/// otherwise what the file system or `SQLite` reports.
pub fn read(path: impl AsRef<Path>, range: Interval) -> Result<Reading, StoreError> {
    // `SQLite` puts the log files next to the target of a link.
    let path = fs::canonicalize(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => StoreError::Missing,
        _ => StoreError::Io(error),
    })?;
    check_log_files(&path)?;
    // No `SQLITE_OPEN_URI`: a path cannot ask for `immutable=1`.
    let connection = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.execute_batch("PRAGMA query_only = ON; PRAGMA temp_store = MEMORY;")?;

    let transaction = connection.unchecked_transaction()?;
    let found: i64 = transaction.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let supported = i64::try_from(migrate::MIGRATIONS.len()).unwrap_or(i64::MAX);
    // A negative version is not a future schema: Horarium numbers versions
    // from 0. Calling it newer would send the user to upgrade a damaged file.
    if found < 0 {
        return Err(StoreError::DamagedSchema { found });
    }
    if found > supported {
        return Err(StoreError::NewerSchema { found, supported });
    }
    if found < supported {
        return Err(StoreError::OlderSchema { found, supported });
    }
    Ok(Reading {
        schema: found,
        spans: rows::overlapping(&transaction, range)?,
        // Newest as `rows::latest` means it: highest timeline, then latest
        // start. A lower timeline can hold a later start.
        tail: rows::read(&transaction, false)?
            .into_iter()
            .max_by_key(|raw| (raw.timeline, raw.span.start().instant())),
        newest_end: rows::latest(&transaction)?.map(|(_, end)| end),
    })
}

/// Refuses a database in WAL mode whose log files are not both there, because
/// even a read-only connection would create them.
fn check_log_files(path: &Path) -> Result<(), StoreError> {
    if files::sibling(path, "-wal").try_exists()? && files::sibling(path, "-shm").try_exists()? {
        return Ok(());
    }
    // Closing a file drops the `POSIX` locks this process holds on it. No
    // connection has any here: one in WAL mode would have both files.
    let mut header = Vec::new();
    File::open(path)?.take(19).read_to_end(&mut header)?;
    // Byte 18 of the header is the write format: 2 is WAL.
    if header.get(18) == Some(&2) {
        return Err(StoreError::NoLogFiles);
    }
    Ok(())
}
