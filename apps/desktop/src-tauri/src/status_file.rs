//! The writer of the status file, by which `horarium status` and `horarium
//! doctor` learn how the app is (ADR-0015). Version 1. It holds no window text.
//! The path comes from `horarium_commands::status_file_path`, the one the
//! reader uses.
//!
//! To be replaced by `horarium_commands::StatusFile::write` (#99).

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use horarium_model::UtcInstant;
use serde_json::json;

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    PathBuf::from(name)
}

/// Replaces the file at `path` in one step, readable by its owner only. Only
/// the instance that records may write it.
pub fn write(path: &Path, now: UtcInstant, accessibility_denied: bool) -> io::Result<()> {
    let status = json!({
        "version": 1,
        "written_at": now.to_string(),
        "pid": std::process::id(),
        "app_version": env!("CARGO_PKG_VERSION"),
        // There is no pause yet.
        "state": "recording",
        "accessibility": if accessibility_denied { "denied" } else { "granted" },
        // Automation states are not reported yet: #99 replaces this writer
        // with `StatusFile::write`, which carries what the collector reports.
        "automation": [],
    });
    let temporary = with_suffix(path, ".tmp");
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
    file.write_all(status.to_string().as_bytes())?;
    // On disk before the rename, so that after a crash the file is the old one
    // or the new one, never an empty one. Either reads as stale then.
    file.sync_all()?;
    fs::rename(&temporary, path)
}
