//! The files around the database: permissions, the lock and the backups.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use crate::StoreError;

/// The part of a backup's name after the database's name.
const BACKUP: &str = ".backup-v";

/// `path` with `suffix` added to its file name.
pub(crate) fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    PathBuf::from(name)
}

/// The backup made before migrating away from schema `version`.
pub(crate) fn backup_path(path: &Path, version: i64) -> PathBuf {
    sibling(path, &format!("{BACKUP}{version}"))
}

/// Creates the directory and the database file if needed, makes the file
/// owner-only, and takes the lock that keeps a second `Store` out.
pub(crate) fn prepare(path: &Path) -> Result<File, StoreError> {
    if let Some(directory) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(directory)?;
    }
    let lock = open_private(&sibling(path, ".lock"))?;
    lock.try_lock().map_err(|error| match error {
        TryLockError::WouldBlock => StoreError::InUse,
        TryLockError::Error(error) => StoreError::Io(error),
    })?;
    // `SQLite` gives the log files the mode of the database file.
    open_private(path)?;
    Ok(lock)
}

/// Opens or creates a file that only its owner can read and write.
pub(crate) fn open_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(path)?;
    // The mode above applies only to a file that did not exist.
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    Ok(file)
}

/// Removes every pre-migration backup of the database at `path`.
pub(crate) fn remove_backups(path: &Path) -> io::Result<()> {
    let Some(name) = path.file_name() else {
        return Ok(());
    };
    let mut prefix = OsString::from(name);
    prefix.push(BACKUP);
    let directory = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        // Only names this module writes: the prefix and a schema version.
        // Anything else next to the database is not ours to delete.
        let file_name = entry.file_name();
        let is_backup = file_name
            .as_encoded_bytes()
            .strip_prefix(prefix.as_encoded_bytes())
            .is_some_and(|version| !version.is_empty() && version.iter().all(u8::is_ascii_digit));
        if is_backup {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}
