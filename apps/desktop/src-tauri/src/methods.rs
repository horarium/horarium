//! Which extraction methods are on, from the user's settings file (ADR-0019).

use std::path::Path;

use horarium_collector_api::built_in_methods;
use horarium_commands::{
    EnabledMethod, exclusions_file_path, load_exclusions, load_settings, settings_file_path,
};

use crate::recording::MethodReport;

/// The methods the person turned on for the database at `database`, and what
/// the status file says about them. A settings file that cannot be used turns
/// every method off and recording goes on: unlike the exclusion list, it can
/// only make the app read more. An application on the exclusion list, the
/// built-in or the user's own, is never read; if the user's list cannot be
/// used, no method is on (and nothing is recorded, see `Recording::start`).
pub fn enabled(database: &Path) -> (Vec<EnabledMethod>, MethodReport) {
    let settings = match load_settings(&settings_file_path(database)) {
        Ok(settings) => settings,
        Err(error) => return none(&error),
    };
    let exclusions = match load_exclusions(&exclusions_file_path(database)) {
        Ok(exclusions) => exclusions,
        Err(error) => return none(&error),
    };
    let (enabled, ignored) = settings.enabled_methods(&built_in_methods(), &exclusions);
    let report = MethodReport {
        ax_field: enabled.iter().map(|e| e.bundle_id.clone()).collect(),
        problems: ignored,
    };
    (enabled, report)
}

/// No method, because of `error`.
fn none(error: &dyn std::error::Error) -> (Vec<EnabledMethod>, MethodReport) {
    eprintln!("{error}");
    let report = MethodReport {
        ax_field: Vec::new(),
        problems: vec![error.to_string()],
    };
    (Vec::new(), report)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    fn database(directory: &TempDir, settings: Option<&str>) -> std::path::PathBuf {
        if let Some(text) = settings {
            let path = directory.path().join("settings.json");
            fs::write(&path, text).expect("write");
            #[cfg(unix)]
            fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
                .expect("mode");
        }
        directory.path().join("horarium.db")
    }

    #[test]
    fn without_a_settings_file_nothing_is_on() {
        let directory = TempDir::new().expect("directory");
        let (enabled, report) = enabled(&database(&directory, None));
        assert_eq!(enabled, Vec::new());
        assert_eq!(report, MethodReport::default());
    }

    #[test]
    fn a_listed_application_is_on_and_reported() {
        let directory = TempDir::new().expect("directory");
        let path = database(&directory, Some(r#"{"ax_field": ["sh.paseo.desktop"]}"#));
        let (enabled, report) = enabled(&path);
        assert_eq!(enabled.len(), 1);
        assert_eq!(report.ax_field, ["sh.paseo.desktop"]);
        assert_eq!(report.problems, Vec::<String>::new());
    }

    /// Writes the user's own exclusion list next to the database.
    fn exclude(database: &Path, text: &str) {
        let path = exclusions_file_path(database);
        fs::write(&path, text).expect("write");
        #[cfg(unix)]
        fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .expect("mode");
    }

    #[test]
    fn an_application_the_user_excluded_is_left_off() {
        let directory = TempDir::new().expect("directory");
        let path = database(&directory, Some(r#"{"ax_field": ["sh.paseo.desktop"]}"#));
        exclude(&path, "bundle_ids:\n  - sh.paseo.desktop\n");
        let (enabled, report) = enabled(&path);
        assert_eq!(enabled, Vec::new());
        assert_eq!(report.ax_field, Vec::<String>::new());
        assert_eq!(report.problems.len(), 1);
        assert!(report.problems[0].contains("excluded"), "{report:?}");
    }

    #[test]
    fn an_unusable_exclusion_list_turns_everything_off() {
        let directory = TempDir::new().expect("directory");
        let path = database(&directory, Some(r#"{"ax_field": ["sh.paseo.desktop"]}"#));
        exclude(&path, "bundle_ids: [unclosed\n");
        let (enabled, report) = enabled(&path);
        assert_eq!(enabled, Vec::new());
        assert_eq!(report.problems.len(), 1);
    }

    #[test]
    fn an_unusable_file_turns_everything_off_and_says_so() {
        let directory = TempDir::new().expect("directory");
        let path = database(&directory, Some("{ not json"));
        let (enabled, report) = enabled(&path);
        assert_eq!(enabled, Vec::new());
        assert_eq!(report.ax_field, Vec::<String>::new());
        assert_eq!(report.problems.len(), 1);
        assert!(report.problems[0].contains("invalid"), "{report:?}");
    }

    #[test]
    fn an_application_without_a_profile_is_reported_and_left_off() {
        let directory = TempDir::new().expect("directory");
        let path = database(&directory, Some(r#"{"ax_field": ["com.example.none"]}"#));
        let (enabled, report) = enabled(&path);
        assert_eq!(enabled, Vec::new());
        assert_eq!(report.problems.len(), 1);
    }
}
