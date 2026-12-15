//! The user's exclusion list: a YAML file next to the database that adds
//! applications and sites to the built-in list (ADR-0012).

use std::error::Error;
use std::fmt;
use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use horarium_collector_api::Exclusions;

/// The most that is read of a file. A longer one is refused, not cut: a list
/// that is cut would silently record what the user excluded.
const MAX_BYTES: u64 = 256 * 1024;

/// The user's exclusion file for the database at `database`: `exclusions.yaml`
/// in the same directory. Through a link, it is in the directory of the
/// link's target, like the status file. A database that does not exist yet is
/// taken as given.
#[must_use]
pub fn exclusions_file_path(database: &Path) -> PathBuf {
    let database = fs::canonicalize(database).unwrap_or_else(|_| database.to_path_buf());
    database
        .parent()
        .map_or_else(PathBuf::new, Path::to_path_buf)
        .join("exclusions.yaml")
}

/// The list to record with: the built-in one plus the user's file at `path`.
/// No file is no user list.
///
/// The file is the same format as `catalog/exclusions.yaml`. It can only add
/// to the built-in list. It must be a regular file that only its owner can
/// access (mode 600 or stricter, such as 400; not a link), and at most 256 KiB. Whose file it
/// is, is not checked: the data directory is the user's own.
///
/// # Errors
///
/// [`ExclusionsFileError`] if there is a file and it cannot be used. A caller
/// must not start recording then: an unreadable list is never an empty one
/// (ADR-0012).
pub fn load_exclusions(path: &Path) -> Result<Exclusions, ExclusionsFileError> {
    let mut list = Exclusions::built_in();
    let Some(text) = read(path)? else {
        return Ok(list);
    };
    let user = Exclusions::parse(&path.display().to_string(), &text)
        .map_err(|error| ExclusionsFileError::Invalid(error.to_string()))?;
    list.extend(user);
    Ok(list)
}

fn read(path: &Path) -> Result<Option<String>, ExclusionsFileError> {
    let Some(file) = open(path)? else {
        return Ok(None);
    };
    // Checked on the opened file, not on the path: the path can be replaced
    // between a check and the open, the opened file cannot.
    let metadata = file.metadata().map_err(ExclusionsFileError::Io)?;
    if !metadata.is_file() {
        return Err(ExclusionsFileError::NotAFile);
    }
    #[cfg(unix)]
    {
        let mode = std::os::unix::fs::PermissionsExt::mode(&metadata.permissions()) & 0o777;
        if mode & 0o077 != 0 {
            return Err(ExclusionsFileError::Shared(mode));
        }
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(ExclusionsFileError::Io)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(ExclusionsFileError::TooLarge);
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| ExclusionsFileError::Invalid("the file is not UTF-8 text".to_owned()))
}

/// Opens `path` for reading. No file is `None`.
///
/// On Unix the open uses `O_NOFOLLOW` and `O_NONBLOCK`: a link could lead to a
/// file that somebody else controls, and a FIFO put in the file's place would
/// wait for a writer forever. macOS is the supported platform.
fn open(path: &Path) -> Result<Option<fs::File>, ExclusionsFileError> {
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
            return Err(ExclusionsFileError::NotAFile);
        }
        _ => fs::File::open(path),
    };
    match opened {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        #[cfg(unix)]
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            Err(ExclusionsFileError::NotAFile)
        }
        Err(error) => Err(ExclusionsFileError::Io(error)),
    }
}

/// Why the user's exclusion file could not be used.
///
/// Not exhaustive, so a match in another crate keeps compiling when a variant
/// is added.
#[derive(Debug)]
#[non_exhaustive]
pub enum ExclusionsFileError {
    /// A file operation failed.
    Io(io::Error),
    /// The path is a link, a directory or something else than a file.
    NotAFile,
    /// Group or others can access it (the mode is given).
    Shared(u32),
    /// It is longer than the limit.
    TooLarge,
    /// The content is not a valid list; the message names the line.
    Invalid(String),
}

impl fmt::Display for ExclusionsFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "cannot read the exclusion file: {error}"),
            Self::NotAFile => f.write_str("the exclusion file is not a regular file"),
            Self::Shared(mode) => write!(
                f,
                "the exclusion file has mode {mode:03o}: others can access it; \
                 restrict it with `chmod 600`"
            ),
            Self::TooLarge => f.write_str("the exclusion file is larger than 256 KiB"),
            Self::Invalid(message) => write!(f, "the exclusion file is invalid: {message}"),
        }
    }
}

impl Error for ExclusionsFileError {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn write(directory: &TempDir, text: &[u8]) -> PathBuf {
        let path = directory.path().join("exclusions.yaml");
        fs::write(&path, text).expect("write");
        #[cfg(unix)]
        fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .expect("mode");
        path
    }

    #[test]
    fn the_file_is_next_to_the_database() {
        assert_eq!(
            exclusions_file_path(Path::new("/nonexistent/dir/horarium.db")),
            Path::new("/nonexistent/dir/exclusions.yaml")
        );
    }

    #[test]
    fn no_file_is_the_built_in_list() {
        let directory = TempDir::new().expect("directory");
        let list = load_exclusions(&directory.path().join("exclusions.yaml")).expect("list");
        assert_eq!(list, Exclusions::built_in());
    }

    #[test]
    fn the_users_list_adds_to_the_built_in_one() {
        let directory = TempDir::new().expect("directory");
        let path = write(
            &directory,
            b"bundle_ids: [com.example.Editor]\nhosts: [bank.example]\n",
        );
        let list = load_exclusions(&path).expect("list");
        assert!(list.excludes_app("com.example.editor"));
        assert!(list.excludes_host("www.bank.example"));
        assert!(list.excludes_app("com.bitwarden.desktop"));
    }

    #[test]
    fn an_empty_file_is_an_error() {
        let directory = TempDir::new().expect("directory");
        let path = write(&directory, b"");
        assert!(matches!(
            load_exclusions(&path),
            Err(ExclusionsFileError::Invalid(_))
        ));
    }

    #[test]
    fn a_broken_file_is_an_error_with_a_line() {
        let directory = TempDir::new().expect("directory");
        let path = write(&directory, b"hosts:\n  - Bank.Example:8080\n");
        let Err(ExclusionsFileError::Invalid(message)) = load_exclusions(&path) else {
            panic!("expected Invalid");
        };
        assert!(message.contains(":2:"), "{message}");
    }

    #[test]
    fn a_file_that_is_not_text_is_an_error() {
        let directory = TempDir::new().expect("directory");
        let path = write(&directory, &[0xff, 0xfe, 0x00]);
        assert!(matches!(
            load_exclusions(&path),
            Err(ExclusionsFileError::Invalid(_))
        ));
    }

    #[test]
    fn a_huge_file_is_refused() {
        let directory = TempDir::new().expect("directory");
        let mut text = b"hosts:\n".to_vec();
        while (text.len() as u64) <= MAX_BYTES {
            text.extend_from_slice(b"  - a.example\n");
        }
        let path = write(&directory, &text);
        assert!(matches!(
            load_exclusions(&path),
            Err(ExclusionsFileError::TooLarge)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_others_can_access_is_refused() {
        let directory = TempDir::new().expect("directory");
        let path = write(&directory, b"hosts: [bank.example]\n");
        for mode in [0o666, 0o644, 0o640, 0o602, 0o604] {
            fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(mode))
                .expect("mode");
            assert!(
                matches!(load_exclusions(&path), Err(ExclusionsFileError::Shared(m)) if m == mode),
                "{mode:o}"
            );
        }
        // Read-only for the owner is fine.
        fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o400))
            .expect("mode");
        assert!(load_exclusions(&path).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_and_a_directory_are_refused() {
        let directory = TempDir::new().expect("directory");
        let target = write(&directory, b"hosts: [bank.example]\n");
        let link = directory.path().join("link.yaml");
        std::os::unix::fs::symlink(&target, &link).expect("link");
        assert!(matches!(
            load_exclusions(&link),
            Err(ExclusionsFileError::NotAFile)
        ));
        assert!(matches!(
            load_exclusions(directory.path()),
            Err(ExclusionsFileError::NotAFile)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_is_refused_without_waiting_for_a_writer() {
        let directory = TempDir::new().expect("directory");
        let path = directory.path().join("exclusions.yaml");
        // `libc::mkfifo` is an unsafe foreign function, and this crate must not
        // use `unsafe` (only `collector-macos` may). `std::os::unix::fs::mkfifo`
        // is still unstable (`unix_mkfifo`), so the test creates the FIFO with
        // the `mkfifo` program.
        let status = std::process::Command::new("mkfifo")
            .arg("-m")
            .arg("600")
            .arg(&path)
            .status()
            .expect("mkfifo");
        assert!(status.success());
        assert!(matches!(
            load_exclusions(&path),
            Err(ExclusionsFileError::NotAFile)
        ));
    }
}
