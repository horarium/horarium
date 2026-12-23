//! The user's settings file: `settings.json` next to the database. Until the
//! app has a settings screen it is where a person turns an extraction method
//! on for an application (ADR-0019).

use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use horarium_collector_api::{AppMethod, Exclusions, Method};
use serde::Deserialize;

use crate::private_file::{self, PrivateFileError};

/// The most that is read of the file.
const MAX_BYTES: u64 = 64 * 1024;

/// The most applications one list may name.
const MAX_APPS: usize = 64;

/// The settings file for the database at `database`: `settings.json` in the
/// same directory. Through a link, it is in the directory of the link's target,
/// like the exclusion file and the status file.
#[must_use]
pub fn settings_file_path(database: &Path) -> PathBuf {
    let database = fs::canonicalize(database).unwrap_or_else(|_| database.to_path_buf());
    database
        .parent()
        .map_or_else(PathBuf::new, Path::to_path_buf)
        .join("settings.json")
}

/// What the file holds. A missing file is [`Settings::default`]: nothing is on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Bundle identifiers of the applications that the `ax_field` method is on
    /// for, such as `["sh.paseo.desktop"]`. Compared without regard to case.
    #[serde(default)]
    pub ax_field: Vec<String>,
}

/// An application that a method is on for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnabledMethod {
    /// The bundle identifier as the profile spells it.
    pub bundle_id: String,
    /// The method of the profile.
    pub method: Method,
}

impl Settings {
    /// The applications the method is on for: those listed whose profile names
    /// it, and that are not excluded (an excluded application is never read).
    /// A listed application without such a profile is left out; the second
    /// value is the entries that were left out and why, for the status file
    /// and `doctor`. An application listed more than once, in any case,
    /// counts once.
    #[must_use]
    pub fn enabled_methods(
        &self,
        methods: &[AppMethod],
        exclusions: &Exclusions,
    ) -> (Vec<EnabledMethod>, Vec<String>) {
        let mut enabled = Vec::new();
        let mut ignored = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for listed in &self.ax_field {
            let key = listed.to_ascii_lowercase();
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            let profile = methods
                .iter()
                .find(|method| method.bundle_id.eq_ignore_ascii_case(listed));
            match profile {
                None => ignored.push(format!("{listed}: no profile names the method")),
                Some(profile) if exclusions.excludes_app(&profile.bundle_id) => {
                    ignored.push(format!("{listed}: the application is excluded"));
                }
                Some(profile) => enabled.push(EnabledMethod {
                    bundle_id: profile.bundle_id.clone(),
                    method: profile.method.clone(),
                }),
            }
        }
        (enabled, ignored)
    }
}

/// Reads the settings at `path`. No file is [`Settings::default`].
///
/// The file is JSON, a regular file that only its owner can access (mode 600
/// or stricter; not a link), at most 64 KiB.
///
/// # Errors
///
/// [`SettingsFileError`] if there is a file and it cannot be used. Unlike the
/// exclusion list, this one only turns a method on, so a caller keeps
/// recording with every method off and reports the problem.
pub fn load_settings(path: &Path) -> Result<Settings, SettingsFileError> {
    let Some(text) = private_file::read(path, MAX_BYTES)? else {
        return Ok(Settings::default());
    };
    let settings: Settings = serde_json::from_str(&text)
        .map_err(|error| SettingsFileError::Invalid(error.to_string()))?;
    if settings.ax_field.len() > MAX_APPS {
        return Err(SettingsFileError::Invalid(format!(
            "`ax_field` lists more than {MAX_APPS} applications"
        )));
    }
    if settings.ax_field.iter().any(|id| id.trim().is_empty()) {
        return Err(SettingsFileError::Invalid(
            "`ax_field` has an empty bundle identifier".to_owned(),
        ));
    }
    Ok(settings)
}

/// Why the settings file could not be used.
///
/// Not exhaustive, so a match in another crate keeps compiling when a variant
/// is added.
#[derive(Debug)]
#[non_exhaustive]
pub enum SettingsFileError {
    /// A file operation failed.
    Io(io::Error),
    /// The path is a link, a directory or something else than a file.
    NotAFile,
    /// Group or others can access it (the mode is given).
    Shared(u32),
    /// It is longer than the limit.
    TooLarge,
    /// The content is not valid settings.
    Invalid(String),
}

impl From<PrivateFileError> for SettingsFileError {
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

impl fmt::Display for SettingsFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "cannot read the settings file: {error}"),
            Self::NotAFile => f.write_str("the settings file is not a regular file"),
            Self::Shared(mode) => write!(
                f,
                "the settings file has mode {mode:03o}: others can access it; \
                 restrict it with `chmod 600`"
            ),
            Self::TooLarge => f.write_str("the settings file is larger than 64 KiB"),
            Self::Invalid(message) => write!(f, "the settings file is invalid: {message}"),
        }
    }
}

impl Error for SettingsFileError {}

#[cfg(test)]
mod tests {
    use super::*;
    use horarium_collector_api::built_in_methods;
    use tempfile::TempDir;

    fn write(directory: &TempDir, text: &[u8]) -> PathBuf {
        let path = directory.path().join("settings.json");
        fs::write(&path, text).expect("write");
        #[cfg(unix)]
        fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .expect("mode");
        path
    }

    #[test]
    fn the_file_is_next_to_the_database() {
        assert_eq!(
            settings_file_path(Path::new("/nonexistent/dir/horarium.db")),
            Path::new("/nonexistent/dir/settings.json")
        );
    }

    #[test]
    fn no_file_turns_nothing_on() {
        let directory = TempDir::new().expect("directory");
        let settings = load_settings(&directory.path().join("settings.json")).expect("settings");
        assert_eq!(settings, Settings::default());
        let (enabled, ignored) =
            settings.enabled_methods(&built_in_methods(), &Exclusions::built_in());
        assert!(enabled.is_empty() && ignored.is_empty());
    }

    #[test]
    fn a_listed_application_with_a_profile_is_enabled() {
        let directory = TempDir::new().expect("directory");
        let path = write(&directory, br#"{"ax_field": ["SH.paseo.desktop"]}"#);
        let settings = load_settings(&path).expect("settings");
        let (enabled, ignored) =
            settings.enabled_methods(&built_in_methods(), &Exclusions::built_in());
        assert!(ignored.is_empty(), "{ignored:?}");
        assert_eq!(enabled.len(), 1);
        assert_eq!(enabled[0].bundle_id, "sh.paseo.desktop");
        assert_eq!(enabled[0].method.field(), "project");
    }

    #[test]
    fn an_unknown_or_excluded_application_is_left_out_with_a_reason() {
        let settings = Settings {
            ax_field: vec![
                "com.example.nothing".to_owned(),
                "sh.paseo.desktop".to_owned(),
            ],
        };
        let mut exclusions = Exclusions::built_in();
        exclusions
            .extend(Exclusions::parse("x.yaml", "bundle_ids: [sh.paseo.desktop]\n").expect("list"));
        let (enabled, ignored) = settings.enabled_methods(&built_in_methods(), &exclusions);
        assert_eq!(enabled, []);
        assert_eq!(ignored.len(), 2);
        assert!(ignored[0].contains("no profile"), "{ignored:?}");
        assert!(ignored[1].contains("excluded"), "{ignored:?}");
    }

    #[test]
    fn an_application_listed_twice_in_any_case_counts_once() {
        let settings = Settings {
            ax_field: vec![
                "sh.paseo.desktop".to_owned(),
                "SH.Paseo.Desktop".to_owned(),
                "com.example.nothing".to_owned(),
                "COM.example.NOTHING".to_owned(),
            ],
        };
        let (enabled, ignored) =
            settings.enabled_methods(&built_in_methods(), &Exclusions::built_in());
        assert_eq!(enabled.len(), 1, "{enabled:?}");
        assert_eq!(enabled[0].bundle_id, "sh.paseo.desktop");
        assert_eq!(ignored.len(), 1, "{ignored:?}");
    }

    #[test]
    fn a_mixed_case_entry_is_checked_against_the_exclusions_as_the_profile_spells_it() {
        let settings = Settings {
            ax_field: vec!["SH.Paseo.Desktop".to_owned()],
        };
        let mut exclusions = Exclusions::built_in();
        exclusions
            .extend(Exclusions::parse("x.yaml", "bundle_ids: [sh.paseo.desktop]\n").expect("list"));
        let (enabled, ignored) = settings.enabled_methods(&built_in_methods(), &exclusions);
        assert_eq!(enabled, []);
        assert_eq!(ignored.len(), 1);
        assert!(ignored[0].contains("excluded"), "{ignored:?}");
    }

    #[test]
    fn an_invalid_file_is_an_error() {
        let directory = TempDir::new().expect("directory");
        for text in [
            &b"{"[..],
            br#"{"ax_fields": []}"#,
            br#"{"ax_field": "sh.paseo.desktop"}"#,
            br#"{"ax_field": [""]}"#,
            &[0xff, 0xfe][..],
        ] {
            let path = write(&directory, text);
            assert!(
                matches!(load_settings(&path), Err(SettingsFileError::Invalid(_))),
                "{}",
                String::from_utf8_lossy(text)
            );
        }
        let many = format!(
            "{{\"ax_field\": [{}]}}",
            vec!["\"a\""; MAX_APPS + 1].join(",")
        );
        let path = write(&directory, many.as_bytes());
        assert!(matches!(
            load_settings(&path),
            Err(SettingsFileError::Invalid(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_shared_file_and_a_link_are_refused() {
        let directory = TempDir::new().expect("directory");
        let path = write(&directory, br#"{"ax_field": []}"#);
        fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o644))
            .expect("mode");
        assert!(matches!(
            load_settings(&path),
            Err(SettingsFileError::Shared(0o644))
        ));
        let target = write(&directory, br#"{"ax_field": []}"#);
        let link = directory.path().join("link.json");
        std::os::unix::fs::symlink(&target, &link).expect("link");
        assert!(matches!(
            load_settings(&link),
            Err(SettingsFileError::NotAFile)
        ));
    }

    #[test]
    fn a_huge_file_is_refused() {
        let directory = TempDir::new().expect("directory");
        let text = vec![b' '; usize::try_from(MAX_BYTES).expect("small") + 1];
        let path = write(&directory, &text);
        assert!(matches!(
            load_settings(&path),
            Err(SettingsFileError::TooLarge)
        ));
    }
}
