//! The audit file of the agent interface: one line for every call of a client
//! of the MCP server that reaches a tool (architecture §10, ADR-0017).

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use horarium_model::UtcInstant;
use serde::Serialize;
use serde_json::Value;

/// A file this large is moved to `<file>.1` before the next line is written,
/// replacing an older `.1`. Nothing compacts a file, so its size is bounded
/// here.
pub const ROTATE_AT: u64 = 4 * 1024 * 1024;

/// The longest line written. The parameters of a call are small by
/// construction; this stops a caller that is not.
const MAX_LINE: usize = 4096;

/// The audit file of the database at `database`: next to it, like the status
/// file ([`status_file_path`](crate::status_file_path)).
#[must_use]
pub fn audit_file_path(database: &Path) -> PathBuf {
    let database = fs::canonicalize(database).unwrap_or_else(|_| database.to_path_buf());
    let mut name = OsString::from(database);
    name.push(".agent-audit.jsonl");
    PathBuf::from(name)
}

/// How a call ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The tool returned a result.
    Ok,
    /// The tool returned an error, or the request was refused.
    Error,
}

/// One call. It never holds window text: `params` has the dates, limits and
/// choices of the request and only whether a free-text filter was given, and
/// the result is counted, not copied. Nothing compacts a file, and a title
/// copied here would outlive the retention of the database (§7).
#[derive(Debug, Serialize)]
pub struct AuditEntry<'a> {
    /// When the call was answered.
    pub time: UtcInstant,
    /// The client's own name for itself, which nobody checked.
    pub client: &'a str,
    /// The tool called.
    pub tool: &'a str,
    /// What was asked.
    pub params: Value,
    /// How it ended.
    pub outcome: Outcome,
    /// The size of the result text in bytes.
    pub result_bytes: usize,
    /// How many rows the result has.
    pub result_items: usize,
}

/// The audit file of one database.
#[derive(Clone, Debug)]
pub struct AuditLog {
    path: PathBuf,
}

impl AuditLog {
    /// The audit file next to `database`.
    #[must_use]
    pub fn beside(database: &Path) -> Self {
        Self {
            path: audit_file_path(database),
        }
    }

    /// The file's path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one line, creating the file readable by its owner only. A link
    /// in its place is not followed.
    ///
    /// # Errors
    ///
    /// What the file system reports, or `InvalidInput` for a line over
    /// 4 KiB. The caller does not hand the result to the client then.
    pub fn append(&self, entry: &AuditEntry<'_>) -> io::Result<()> {
        let mut line = serde_json::to_vec(entry)?;
        line.push(b'\n');
        if line.len() > MAX_LINE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the audit line is too long",
            ));
        }
        // Rotation looks at the path (`symlink_metadata`) and the open below is a
        // separate step, so two writers can race: a line may land in a fresh
        // file, a file left wider than 0o600 stays open until `set_permissions`
        // narrows it, and when two writers both rotate, the second `rename`
        // fails (this call returns that error and writes nothing) or replaces
        // `.1` with the new file. A line already written is never torn: it is
        // one `O_APPEND` write of at most 4 KiB. All of this is accepted: the
        // directory is the owner's, one process handles its calls one at a time,
        // and only two `horarium mcp` processes (two clients) can meet here.
        self.rotate()?;
        let mut options = OpenOptions::new();
        options.append(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = options.open(&self.path)?;
        // The mode above is narrowed by the umask, and a file that was there
        // before may have been wider.
        #[cfg(unix)]
        file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        file.write_all(&line)?;
        file.sync_data()
    }

    fn rotate(&self) -> io::Result<()> {
        match fs::symlink_metadata(&self.path) {
            Ok(meta) if meta.is_file() && meta.len() >= ROTATE_AT => {
                let mut old = OsString::from(&self.path);
                old.push(".1");
                fs::rename(&self.path, old)
            }
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}
