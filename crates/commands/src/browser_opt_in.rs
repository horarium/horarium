//! The browsers whose windows are recorded although they cannot say whether
//! they are private (ADR-0021): a JSON file next to the database, written when
//! the app changes the opt-in (its switch in the window is issue #192)
//! and read when the recorder starts.
//!
//! Nothing is opted in until the person says so, and a file that cannot be
//! used is an error the caller answers by withholding, never by recording.

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::private_file::{self, PrivateFileError};

/// The most that is read of the file.
const MAX_BYTES: u64 = 16 * 1024;
/// The version of the format; a file with another one is refused.
const VERSION: u32 = 1;
/// The most browsers a file may name. Horarium knows fewer than twenty.
const MAX_BROWSERS: usize = 64;
/// The longest bundle identifier accepted.
const MAX_ID_LEN: usize = 155;

/// The file for the database at `database`: `browsers.json` in the same
/// directory. Through a link, it is in the directory of the link's target, like
/// the exclusion file. A database that does not exist yet is taken as given.
#[must_use]
pub fn browser_opt_in_path(database: &Path) -> PathBuf {
    let database = fs::canonicalize(database).unwrap_or_else(|_| database.to_path_buf());
    database
        .parent()
        .map_or_else(PathBuf::new, Path::to_path_buf)
        .join("browsers.json")
}

/// The browsers the person chose to record titles and addresses of where
/// private windows cannot be detected. Empty by default.
///
/// A browser is named by its bundle identifier. Whether one is a browser that
/// needs the opt-in is for the collector to say: an identifier it does not
/// know has no effect.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserOptIn {
    version: u32,
    record_unknown_private: BTreeSet<String>,
}

impl Default for BrowserOptIn {
    fn default() -> Self {
        Self::none()
    }
}

impl BrowserOptIn {
    /// Nothing opted in.
    #[must_use]
    pub fn none() -> Self {
        Self {
            version: VERSION,
            record_unknown_private: BTreeSet::new(),
        }
    }

    /// The bundle identifiers of the opted-in browsers, in order.
    pub fn bundle_ids(&self) -> impl Iterator<Item = &str> {
        self.record_unknown_private.iter().map(String::as_str)
    }

    /// Whether `bundle_id` is opted in.
    #[must_use]
    pub fn contains(&self, bundle_id: &str) -> bool {
        self.record_unknown_private.contains(bundle_id)
    }

    /// Opts `bundle_id` in or out.
    ///
    /// # Errors
    ///
    /// [`BrowserOptInError::Invalid`] if `bundle_id` is not a bundle
    /// identifier, or if opting in would exceed the limit. Opting out never
    /// fails.
    pub fn set(&mut self, bundle_id: &str, record: bool) -> Result<(), BrowserOptInError> {
        if !record {
            self.record_unknown_private.remove(bundle_id);
            return Ok(());
        }
        check_id(bundle_id)?;
        if !self.record_unknown_private.contains(bundle_id)
            && self.record_unknown_private.len() >= MAX_BROWSERS
        {
            return Err(BrowserOptInError::Invalid(format!(
                "more than {MAX_BROWSERS} browsers"
            )));
        }
        self.record_unknown_private.insert(bundle_id.to_owned());
        Ok(())
    }

    fn check(&self) -> Result<(), BrowserOptInError> {
        if self.version != VERSION {
            return Err(BrowserOptInError::Invalid(format!(
                "version {} is not supported (expected {VERSION})",
                self.version
            )));
        }
        if self.record_unknown_private.len() > MAX_BROWSERS {
            return Err(BrowserOptInError::Invalid(format!(
                "more than {MAX_BROWSERS} browsers"
            )));
        }
        self.record_unknown_private
            .iter()
            .try_for_each(|id| check_id(id))
    }
}

/// A bundle identifier is reverse-DNS text: ASCII letters, digits, `-`, `.`
/// and `_`. Anything else is refused so that a file cannot carry text that
/// means more than a name.
fn check_id(id: &str) -> Result<(), BrowserOptInError> {
    let valid = !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'));
    if valid {
        Ok(())
    } else {
        Err(BrowserOptInError::Invalid(
            "a browser must be named by its bundle identifier".to_owned(),
        ))
    }
}

/// The opt-in at `path`. No file is no opt-in.
///
/// The file must be a regular file that only its owner can access (mode 600 or
/// stricter; not a link), at most 16 KiB.
///
/// # Errors
///
/// [`BrowserOptInError`] if there is a file and it cannot be used. A caller
/// must then record as if nothing were opted in: an unreadable choice is never
/// a yes.
pub fn load_browser_opt_in(path: &Path) -> Result<BrowserOptIn, BrowserOptInError> {
    let Some(text) = private_file::read(path, MAX_BYTES).map_err(BrowserOptInError::from)? else {
        return Ok(BrowserOptIn::none());
    };
    let opt_in: BrowserOptIn = serde_json::from_str(&text)
        .map_err(|error| BrowserOptInError::Invalid(error.to_string()))?;
    opt_in.check()?;
    Ok(opt_in)
}

/// Writes `opt_in` to `path` in one step, readable by its owner only. The
/// directory must exist. Only one process may write. A file that is refused by
/// [`load_browser_opt_in`] (a link, say) is replaced, not followed.
///
/// # Errors
///
/// [`BrowserOptInError::Invalid`] if `opt_in` would not load, or
/// [`BrowserOptInError::Io`] with what the file system reports; the old file
/// is then left as it was.
pub fn save_browser_opt_in(path: &Path, opt_in: &BrowserOptIn) -> Result<(), BrowserOptInError> {
    opt_in.check()?;
    let mut text = serde_json::to_string_pretty(opt_in)
        .map_err(|error| BrowserOptInError::Invalid(error.to_string()))?;
    text.push('\n');
    private_file::write(path, text.as_bytes()).map_err(BrowserOptInError::Io)
}

/// Why the browser opt-in could not be read or written.
///
/// Not exhaustive, so a match in another crate keeps compiling when a variant
/// is added.
#[derive(Debug)]
#[non_exhaustive]
pub enum BrowserOptInError {
    /// A file operation failed.
    Io(io::Error),
    /// The path is a link, a directory or something else than a file.
    NotAFile,
    /// Group or others can access it (the mode is given).
    Shared(u32),
    /// It is longer than the limit.
    TooLarge,
    /// The content is not a valid opt-in; the message says what is wrong.
    Invalid(String),
}

impl From<PrivateFileError> for BrowserOptInError {
    fn from(error: PrivateFileError) -> Self {
        match error {
            PrivateFileError::Io(error) => Self::Io(error),
            PrivateFileError::NotAFile => Self::NotAFile,
            PrivateFileError::Shared(mode) => Self::Shared(mode),
            PrivateFileError::TooLarge => Self::TooLarge,
            PrivateFileError::NotText => Self::Invalid("the file is not UTF-8 text".to_owned()),
        }
    }
}

impl fmt::Display for BrowserOptInError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "cannot use the browser opt-in file: {error}"),
            Self::NotAFile => f.write_str("the browser opt-in file is not a regular file"),
            Self::Shared(mode) => write!(
                f,
                "the browser opt-in file has mode {mode:03o}: others can access it; \
                 restrict it with `chmod 600`"
            ),
            Self::TooLarge => f.write_str("the browser opt-in file is larger than 16 KiB"),
            Self::Invalid(message) => {
                write!(f, "the browser opt-in file is invalid: {message}")
            }
        }
    }
}

impl Error for BrowserOptInError {}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write(directory: &TempDir, text: &[u8]) -> PathBuf {
        let path = directory.path().join("browsers.json");
        fs::write(&path, text).expect("write");
        #[cfg(unix)]
        fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .expect("mode");
        path
    }

    #[test]
    fn the_file_is_next_to_the_database() {
        assert_eq!(
            browser_opt_in_path(Path::new("/nonexistent/dir/horarium.db")),
            Path::new("/nonexistent/dir/browsers.json")
        );
    }

    #[test]
    fn no_file_is_no_opt_in() {
        let directory = TempDir::new().expect("directory");
        let opt_in = load_browser_opt_in(&directory.path().join("browsers.json")).expect("load");
        assert_eq!(opt_in, BrowserOptIn::none());
        assert_eq!(opt_in.bundle_ids().count(), 0);
    }

    #[test]
    fn a_saved_choice_is_loaded_again() {
        let directory = TempDir::new().expect("directory");
        let path = directory.path().join("browsers.json");
        let mut opt_in = BrowserOptIn::none();
        opt_in.set("com.apple.Safari", true).expect("set");
        opt_in.set("org.mozilla.firefox", true).expect("set");
        opt_in.set("org.mozilla.firefox", false).expect("set");
        save_browser_opt_in(&path, &opt_in).expect("save");
        let loaded = load_browser_opt_in(&path).expect("load");
        assert_eq!(loaded, opt_in);
        assert!(loaded.contains("com.apple.Safari"));
        assert!(!loaded.contains("org.mozilla.firefox"));
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(
                &fs::metadata(&path).expect("meta").permissions()
            ) & 0o777,
            0o600
        );
    }

    #[test]
    fn saving_replaces_a_link_instead_of_following_it() {
        let directory = TempDir::new().expect("directory");
        let target = directory.path().join("elsewhere");
        fs::write(&target, "keep").expect("write");
        #[cfg(unix)]
        {
            let path = directory.path().join("browsers.json");
            std::os::unix::fs::symlink(&target, &path).expect("link");
            save_browser_opt_in(&path, &BrowserOptIn::none()).expect("save");
            assert_eq!(fs::read_to_string(&target).expect("read"), "keep");
            assert!(load_browser_opt_in(&path).is_ok());
        }
    }

    #[test]
    fn a_broken_file_is_an_error() {
        let directory = TempDir::new().expect("directory");
        for text in [
            &b""[..],
            b"not json",
            b"{}",
            b"{\"version\":2,\"record_unknown_private\":[]}",
            b"{\"version\":1,\"record_unknown_private\":[],\"extra\":1}",
            b"{\"version\":1,\"record_unknown_private\":[\"a b\"]}",
            b"{\"version\":1,\"record_unknown_private\":[\"\"]}",
            b"{\"version\":1,\"record_unknown_private\":[1]}",
            &[0xff, 0xfe],
        ] {
            let path = write(&directory, text);
            assert!(
                matches!(
                    load_browser_opt_in(&path),
                    Err(BrowserOptInError::Invalid(_))
                ),
                "{}",
                String::from_utf8_lossy(text)
            );
        }
    }

    #[test]
    fn a_file_with_too_many_or_too_long_names_is_refused() {
        let directory = TempDir::new().expect("directory");
        let many: Vec<String> = (0..=MAX_BROWSERS)
            .map(|n| format!("\"com.example.b{n}\""))
            .collect();
        let long = format!("\"{}\"", "a".repeat(MAX_ID_LEN + 1));
        for list in [many.join(","), long] {
            let text = format!("{{\"version\":1,\"record_unknown_private\":[{list}]}}");
            let path = write(&directory, text.as_bytes());
            assert!(
                matches!(
                    load_browser_opt_in(&path),
                    Err(BrowserOptInError::Invalid(_))
                ),
                "{}",
                &text[..text.len().min(60)]
            );
        }
    }

    #[test]
    fn too_many_or_too_long_names_are_refused() {
        let mut opt_in = BrowserOptIn::none();
        assert!(opt_in.set(&"a".repeat(MAX_ID_LEN + 1), true).is_err());
        for n in 0..MAX_BROWSERS {
            opt_in.set(&format!("com.example.b{n}"), true).expect("set");
        }
        assert!(opt_in.set("com.example.one-more", true).is_err());
        // Naming one that is there already, and opting out, still work.
        opt_in.set("com.example.b0", true).expect("again");
        opt_in.set("com.example.b0", false).expect("out");
        assert!(opt_in.set("com.example.one-more", true).is_ok());
    }

    #[test]
    fn a_name_that_is_not_a_bundle_identifier_is_refused() {
        let mut opt_in = BrowserOptIn::none();
        for id in [
            "",
            "com.example/x",
            "com example",
            "com.exämple",
            "a\nb",
            "\"; rm",
        ] {
            assert!(opt_in.set(id, true).is_err(), "{id:?}");
        }
        assert_eq!(opt_in, BrowserOptIn::none());
    }

    #[test]
    fn a_huge_file_is_refused() {
        let directory = TempDir::new().expect("directory");
        let path = write(
            &directory,
            &vec![b' '; usize::try_from(MAX_BYTES + 1).expect("fits")],
        );
        assert!(matches!(
            load_browser_opt_in(&path),
            Err(BrowserOptInError::TooLarge)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_others_can_access_is_refused() {
        let directory = TempDir::new().expect("directory");
        let path = write(&directory, b"{\"version\":1,\"record_unknown_private\":[]}");
        fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o644))
            .expect("mode");
        assert!(matches!(
            load_browser_opt_in(&path),
            Err(BrowserOptInError::Shared(0o644))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_file_is_refused() {
        let directory = TempDir::new().expect("directory");
        let target = write(&directory, b"{\"version\":1,\"record_unknown_private\":[]}");
        let link = directory.path().join("link.json");
        std::os::unix::fs::symlink(&target, &link).expect("link");
        assert!(matches!(
            load_browser_opt_in(&link),
            Err(BrowserOptInError::NotAFile)
        ));
    }
}
