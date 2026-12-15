use std::error::Error;
use std::fmt;
use std::io;

/// Why a [`Store`](crate::Store) call failed.
///
/// No message quotes what was recorded.
#[derive(Debug)]
pub enum StoreError {
    /// A file operation failed.
    Io(io::Error),
    /// `SQLite` reported an error.
    Sqlite(rusqlite::Error),
    /// Another `Store` has this database open.
    InUse,
    /// Something else is reading the database, so its log could not be emptied.
    Busy,
    /// The database has a schema newer than this version understands.
    NewerSchema {
        /// The version of the database.
        found: i64,
        /// The latest version this build knows.
        supported: i64,
    },
    /// The schema version is negative. Horarium only writes versions from 0
    /// up, so this file is damaged, not written by a newer release.
    DamagedSchema {
        /// The version read from the database.
        found: i64,
    },
    /// There is no database to read.
    Missing,
    /// The `-wal` or `-shm` file of the database is not there, and reading
    /// would create it. A copied or restored database looks like this.
    NoLogFiles,
    /// The database has a schema that only [`Store::open`](crate::Store::open)
    /// can migrate; a reader changes nothing.
    OlderSchema {
        /// The version of the database.
        found: i64,
        /// The latest version this build knows.
        supported: i64,
    },
    /// A time is outside the range the database can hold: nanoseconds since the
    /// Unix epoch in an `i64`, from 1677-09-21T00:12:43Z to 2262-04-11T23:47:16Z.
    TimeOutOfRange,
    /// A stored row could not be read back.
    Corrupt {
        /// `raw_span.id` of the row, or `None` for a value that is not one row's.
        row: Option<i64>,
        /// The column or kind of value that is invalid.
        column: &'static str,
    },
}

impl StoreError {
    /// A value that is invalid and not known to belong to one row.
    pub(crate) fn corrupt(column: &'static str) -> Self {
        Self::Corrupt { row: None, column }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "cannot access the database files: {error}"),
            Self::Sqlite(error) => write!(f, "database error: {error}"),
            Self::InUse => f.write_str("the database is already open"),
            Self::Busy => f.write_str("the database is being read by another program"),
            Self::NewerSchema { found, supported } => write!(
                f,
                "the database has schema version {found}, newer than the supported {supported}"
            ),
            Self::DamagedSchema { found } => write!(
                f,
                "the database is damaged: schema version {found} is not a version Horarium writes"
            ),
            Self::Missing => f.write_str("there is no database"),
            Self::NoLogFiles => f.write_str(
                "the database has no log files next to it: start Horarium once to create them",
            ),
            Self::OlderSchema { found, supported } => write!(
                f,
                "the database has schema version {found}, older than the supported {supported}: \
                 start Horarium to migrate it"
            ),
            Self::TimeOutOfRange => f.write_str("a time is outside the supported range"),
            Self::Corrupt {
                row: Some(row),
                column,
            } => write!(f, "a stored value is invalid: {column} of row {row}"),
            Self::Corrupt { row: None, column } => {
                write!(f, "a stored value is invalid: {column}")
            }
        }
    }
}

impl Error for StoreError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Sqlite(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}
