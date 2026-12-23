//! The status file: what the app says about itself to a process that cannot ask
//! it (ADR-0015). The format is internal to Horarium.

use std::error::Error;
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use horarium_model::UtcInstant;
use serde::{Deserialize, Serialize};

/// The version of the format this build reads and writes.
pub const STATUS_FILE_VERSION: u32 = 2;

/// A status file older than this says nothing about the present. The app
/// rewrites it at least every 10 seconds and at every change.
pub const STALE_AFTER: Duration = Duration::from_secs(30);

/// The most that is read of a file.
const MAX_BYTES: u64 = 64 * 1024;

/// The status file of the database at `database`: next to it. Through a
/// link, next to the link's target, which is where `SQLite` keeps its log
/// files and what [`horarium_store::read`] opens. A database that does not
/// exist yet is taken as given.
#[must_use]
pub fn status_file_path(database: &Path) -> PathBuf {
    let database = fs::canonicalize(database).unwrap_or_else(|_| database.to_path_buf());
    let mut name = OsString::from(database);
    name.push(".status.json");
    PathBuf::from(name)
}

/// Whether the app records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingState {
    /// Collection is running.
    Recording,
    /// A person paused it.
    Paused,
}

/// The state of one system permission, as the app last saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// Granted.
    Granted,
    /// Needed and not granted.
    Denied,
    /// Not needed, or not asked yet.
    Unknown,
}

/// The Automation permission towards one browser.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Automation {
    /// The bundle identifier of the browser.
    pub browser: String,
    /// What the system allowed.
    pub access: Access,
    /// When the app last learned it.
    pub checked_at: UtcInstant,
}

/// The content of the status file. It holds no window text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusFile {
    /// [`STATUS_FILE_VERSION`].
    pub version: u32,
    /// When the app wrote it.
    pub written_at: UtcInstant,
    /// The process of the app.
    pub pid: u32,
    /// The version of the app.
    pub app_version: String,
    /// Recording or paused.
    pub state: RecordingState,
    /// The Accessibility permission.
    pub accessibility: Access,
    /// Automation, one entry per browser the app has tried.
    pub automation: Vec<Automation>,
    /// The browsers whose private windows are recorded because the person
    /// opted in (ADR-0021): bundle identifiers, empty when there are none.
    pub records_private: Vec<String>,
    /// The bundle identifiers of the applications the `ax_field` method is on
    /// for (ADR-0019). Absent in a file of an older app.
    #[serde(default)]
    pub ax_field: Vec<String>,
    /// What is wrong with the settings: an unusable file, or an entry that was
    /// left out. It holds no window text. Absent in a file of an older app.
    #[serde(default)]
    pub settings_problems: Vec<String>,
}

impl StatusFile {
    /// Whether it was written within [`STALE_AFTER`] of `now`. A time further
    /// ahead than that is not trusted either.
    #[must_use]
    pub fn is_fresh(&self, now: UtcInstant) -> bool {
        now.duration_since(self.written_at).unsigned_abs() <= STALE_AFTER
    }

    /// Replaces the file at `path` in one step, readable by its owner only.
    /// The directory must exist. Only one process may write.
    ///
    /// # Errors
    ///
    /// What the file system reports. The old file is then left as it was.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        let mut temporary = OsString::from(path);
        temporary.push(".tmp");
        let temporary = PathBuf::from(temporary);
        // Left over from a run that died. `create_new` also refuses a link.
        match fs::remove_file(&temporary) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&temporary)?;
        // The mode above is narrowed by the umask.
        #[cfg(unix)]
        file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    }

    /// Reads the file at `path`; `None` if there is none.
    ///
    /// # Errors
    ///
    /// [`StatusFileError`] if it cannot be read, is not a status file or has
    /// another version.
    pub fn read(path: &Path) -> Result<Option<Self>, StatusFileError> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(StatusFileError::Io(error)),
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES)
            .read_to_end(&mut bytes)
            .map_err(StatusFileError::Io)?;
        // The version first: another one may have another shape.
        let Versioned { version } =
            serde_json::from_slice(&bytes).map_err(|_| StatusFileError::Invalid)?;
        if version != STATUS_FILE_VERSION {
            return Err(StatusFileError::Version(version));
        }
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| StatusFileError::Invalid)
    }
}

/// What every version of the format has.
#[derive(Deserialize)]
struct Versioned {
    version: u32,
}

/// Why a status file could not be read.
#[derive(Debug)]
pub enum StatusFileError {
    /// A file operation failed.
    Io(io::Error),
    /// The content is not a status file.
    Invalid,
    /// It has a version this build does not know.
    Version(u32),
}

impl fmt::Display for StatusFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "cannot read the status file: {error}"),
            Self::Invalid => f.write_str("the status file is damaged"),
            Self::Version(found) => write!(
                f,
                "the status file has version {found}, not {STATUS_FILE_VERSION}"
            ),
        }
    }
}

impl Error for StatusFileError {}
