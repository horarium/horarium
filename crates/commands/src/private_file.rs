//! Reading and writing the small files next to the database that only their
//! owner may access: the user's exclusion list, the browser opt-in and the
//! settings file.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

/// Why a private file could not be read.
#[derive(Debug)]
pub(crate) enum PrivateFileError {
    /// A file operation failed.
    Io(io::Error),
    /// The path is a link, a directory or something else than a file.
    NotAFile,
    /// Group or others can access it (the mode is given).
    Shared(u32),
    /// It is longer than the limit.
    TooLarge,
    /// The content is not UTF-8 text.
    NotText,
}

/// Reads the file at `path`; `None` if there is none. At most `max` bytes: a
/// longer file is refused, not cut. It must be a regular file that only its
/// owner can access (mode 600 or stricter; not a link).
///
/// # Errors
///
/// [`PrivateFileError`] if there is a file and it cannot be used.
pub(crate) fn read(path: &Path, max: u64) -> Result<Option<String>, PrivateFileError> {
    let Some(file) = open(path)? else {
        return Ok(None);
    };
    // Checked on the opened file, not on the path: the path can be replaced
    // between a check and the open, the opened file cannot.
    let metadata = file.metadata().map_err(PrivateFileError::Io)?;
    if !metadata.is_file() {
        return Err(PrivateFileError::NotAFile);
    }
    #[cfg(unix)]
    {
        let mode = std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()) & 0o777;
        if mode & 0o077 != 0 {
            return Err(PrivateFileError::Shared(mode));
        }
    }
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(PrivateFileError::Io)?;
    if bytes.len() as u64 > max {
        return Err(PrivateFileError::TooLarge);
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| PrivateFileError::NotText)
}

/// Opens `path` for reading. No file is `None`.
///
/// On Unix the open uses `O_NOFOLLOW` and `O_NONBLOCK`: a link could lead to a
/// file that somebody else controls, and a FIFO put in the file's place would
/// wait for a writer forever. macOS is the supported platform.
fn open(path: &Path) -> Result<Option<fs::File>, PrivateFileError> {
    #[cfg(unix)]
    let opened = {
        use std::os::unix::fs::OpenOptionsExt as _;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
    };
    // Best-effort, and not the path that ships: macOS is the supported
    // platform. `symlink_metadata` and `File::open` are separate steps, so the
    // path can be replaced between them, and `File::open` on a FIFO blocks
    // until a writer appears.
    #[cfg(not(unix))]
    let opened = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(PrivateFileError::NotAFile);
        }
        _ => fs::File::open(path),
    };
    match opened {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        #[cfg(unix)]
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => Err(PrivateFileError::NotAFile),
        Err(error) => Err(PrivateFileError::Io(error)),
    }
}

/// Replaces the file at `path` in one step, readable by its owner only. The
/// directory must exist. Only one process may write. The owner-only mode and
/// the directory sync apply on Unix only: macOS is the supported platform.
///
/// # Errors
///
/// What the file system reports. The old file is then left as it was.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temporary = OsString::from(path);
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    // Left over from a run that died. `create_new` also refuses a link.
    match fs::remove_file(&temporary) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let written = write_temporary(&temporary, bytes).and_then(|()| fs::rename(&temporary, path));
    if let Err(error) = written {
        // Best-effort: the original error is the one to report, and nothing
        // reads the temporary file.
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    // Until the directory is synced, a crash can bring the old file back.
    // Best-effort: the new file is in place either way.
    #[cfg(unix)]
    if let Some(directory) = path.parent() {
        let _ = fs::File::open(directory).and_then(|directory| directory.sync_all());
    }
    Ok(())
}

/// Creates `temporary` (owner-only) and writes `bytes` to it, synced.
fn write_temporary(temporary: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(temporary)?;
    // The mode above is narrowed by the umask.
    #[cfg(unix)]
    file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_rename_leaves_no_temporary_file_and_the_target_as_it_was() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("browsers.json");
        write(&path, b"old").unwrap();
        // Make the rename fail: the target is a non-empty directory.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("keep"), b"old").unwrap();

        assert!(write(&path, b"new").is_err());

        assert!(!directory.path().join("browsers.json.tmp").exists());
        assert_eq!(fs::read(path.join("keep")).unwrap(), b"old");
    }

    #[test]
    fn a_successful_write_leaves_no_temporary_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("browsers.json");
        write(&path, b"one").unwrap();
        write(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert!(!directory.path().join("browsers.json.tmp").exists());
    }
}
