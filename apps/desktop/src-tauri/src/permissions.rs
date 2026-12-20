//! What the permissions screen reads and does: the state of Accessibility and
//! of Automation for each installed browser, and opening the matching pane of
//! System Settings. The state types are generated for TypeScript
//! (`ui/src/generated/`), like the Today types.

use std::io;
use std::process::Command;

use horarium_collector_api::{Automation, Permission, PermissionReport};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The state of the Accessibility permission, the one the app needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub enum AccessibilityState {
    Granted,
    Denied,
    /// This build has no such permission (it does not collect).
    NotRequired,
}

/// The state of the Automation permission towards one browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub enum BrowserState {
    Granted,
    Declined,
    /// The system asks the first time the browser is read.
    NotDetermined,
    /// The system cannot tell now, because the browser is not running.
    Unknown,
}

/// What the permissions screen shows.
#[derive(Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct PermissionsView {
    #[ts(inline)]
    pub accessibility: AccessibilityState,
    /// The installed browsers Horarium can ask. Empty if there are none.
    #[ts(inline)]
    pub browsers: Vec<BrowserView>,
}

/// One installed browser and what the system allowed.
#[derive(Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct BrowserView {
    /// The bundle identifier, which is the key of the row.
    pub bundle_id: String,
    /// What a person calls it; the bundle identifier of one that is not known.
    pub name: String,
    #[ts(inline)]
    pub state: BrowserState,
}

impl From<&PermissionReport> for PermissionsView {
    fn from(report: &PermissionReport) -> Self {
        Self {
            accessibility: match report.accessibility {
                Permission::Granted => AccessibilityState::Granted,
                Permission::Denied => AccessibilityState::Denied,
                Permission::NotRequired => AccessibilityState::NotRequired,
            },
            browsers: report
                .automation
                .iter()
                .filter_map(|browser| {
                    let state = match browser.state {
                        Automation::Granted => BrowserState::Granted,
                        Automation::Denied => BrowserState::Declined,
                        Automation::NotDetermined => BrowserState::NotDetermined,
                        Automation::Unknown => BrowserState::Unknown,
                        Automation::NotInstalled => return None,
                    };
                    Some(BrowserView {
                        bundle_id: browser.bundle_id.clone(),
                        name: browser_name(&browser.bundle_id).to_owned(),
                        state,
                    })
                })
                .collect(),
        }
    }
}

/// The name of a browser the collector asks; the identifier of another.
fn browser_name(bundle_id: &str) -> &str {
    match bundle_id {
        "com.apple.Safari" => "Safari",
        "com.apple.SafariTechnologyPreview" => "Safari Technology Preview",
        "com.google.Chrome" => "Google Chrome",
        "com.google.Chrome.beta" => "Google Chrome Beta",
        "com.google.Chrome.canary" => "Google Chrome Canary",
        "org.chromium.Chromium" => "Chromium",
        "com.microsoft.edgemac" => "Microsoft Edge",
        "com.brave.Browser" => "Brave",
        "com.vivaldi.Vivaldi" => "Vivaldi",
        "com.operasoftware.Opera" => "Opera",
        "company.thebrowser.Browser" => "Arc",
        other => other,
    }
}

/// The panes of System Settings the screen may open. A closed list: the
/// window sends one of these names and never a URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub enum Pane {
    Accessibility,
    Automation,
}

impl Pane {
    /// The `x-apple.systempreferences:` URL of the pane.
    pub const fn url(self) -> &'static str {
        match self {
            Self::Accessibility => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
            Self::Automation => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Automation"
            }
        }
    }
}

/// Opens `pane` with `open`, which receives its URL.
///
/// # Errors
///
/// What `open` reports, as a message for a person.
pub fn open_pane(pane: Pane, open: impl FnOnce(&str) -> io::Result<()>) -> Result<(), String> {
    open(pane.url()).map_err(|error| format!("cannot open System Settings: {error}"))
}

/// Opens a URL with the system's `open`. Only [`Pane::url`] values reach it.
pub fn open_with_system(url: &str) -> io::Result<()> {
    if !cfg!(target_os = "macos") {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "only macOS has these settings",
        ));
    }
    let status = Command::new("/usr/bin/open").arg(url).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("open failed: {status}")))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use horarium_collector_api::BrowserAutomation;

    use super::*;

    fn browser(bundle_id: &str, state: Automation) -> BrowserAutomation {
        BrowserAutomation {
            bundle_id: bundle_id.to_owned(),
            state,
        }
    }

    #[test]
    fn a_report_becomes_the_view_without_the_browsers_that_are_not_installed() {
        let report = PermissionReport {
            accessibility: Permission::Denied,
            automation: vec![
                browser("com.google.Chrome", Automation::Granted),
                browser("com.brave.Browser", Automation::NotInstalled),
                browser("com.apple.Safari", Automation::Denied),
                browser("com.example.Other", Automation::NotDetermined),
                browser("company.thebrowser.Browser", Automation::Unknown),
            ],
            private_unknown: Vec::new(),
        };
        let view = PermissionsView::from(&report);
        assert_eq!(view.accessibility, AccessibilityState::Denied);
        let rows: Vec<_> = view
            .browsers
            .iter()
            .map(|b| (b.name.as_str(), b.state))
            .collect();
        assert_eq!(
            rows,
            [
                ("Google Chrome", BrowserState::Granted),
                ("Safari", BrowserState::Declined),
                ("com.example.Other", BrowserState::NotDetermined),
                ("Arc", BrowserState::Unknown),
            ]
        );
    }

    #[test]
    fn no_browsers_is_an_empty_list() {
        let report = PermissionReport {
            accessibility: Permission::Granted,
            automation: Vec::new(),
            private_unknown: Vec::new(),
        };
        assert_eq!(
            serde_json::to_value(PermissionsView::from(&report)).expect("json"),
            serde_json::json!({ "accessibility": "granted", "browsers": [] })
        );
    }

    #[test]
    fn the_wire_shape_is_camel_case() {
        let report = PermissionReport {
            accessibility: Permission::NotRequired,
            automation: vec![browser("com.google.Chrome", Automation::NotDetermined)],
            private_unknown: Vec::new(),
        };
        assert_eq!(
            serde_json::to_value(PermissionsView::from(&report)).expect("json"),
            serde_json::json!({
                "accessibility": "notRequired",
                "browsers": [{
                    "bundleId": "com.google.Chrome",
                    "name": "Google Chrome",
                    "state": "notDetermined",
                }],
            })
        );
    }

    #[test]
    fn only_the_known_pane_names_are_accepted() {
        let pane = |name: &str| serde_json::from_value::<Pane>(serde_json::json!(name));
        assert_eq!(pane("accessibility").expect("pane"), Pane::Accessibility);
        assert_eq!(pane("automation").expect("pane"), Pane::Automation);
        for other in [
            "",
            "Accessibility",
            "camera",
            "Privacy_Camera",
            "https://example.com",
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Camera",
            "file:///etc/passwd",
        ] {
            assert!(pane(other).is_err(), "{other:?} was accepted");
        }
    }

    #[test]
    fn each_pane_opens_its_own_settings_url_and_nothing_else() {
        for (pane, url) in [
            (Pane::Accessibility, "Privacy_Accessibility"),
            (Pane::Automation, "Privacy_Automation"),
        ] {
            let mut opened = Vec::new();
            open_pane(pane, |u| {
                opened.push(u.to_owned());
                Ok(())
            })
            .expect("open");
            assert_eq!(
                opened,
                [format!(
                    "x-apple.systempreferences:com.apple.preference.security?{url}"
                )]
            );
        }
    }

    #[test]
    fn a_failed_open_is_reported() {
        let error =
            open_pane(Pane::Automation, |_| Err(io::Error::other("no"))).expect_err("failure");
        assert!(error.contains("cannot open System Settings"), "{error}");
    }

    fn generated(name: &str) -> String {
        format!(
            "{}/../ui/src/generated/{name}.ts",
            env!("CARGO_MANIFEST_DIR")
        )
    }

    fn check(name: &str, current: &str) {
        let path = generated(name);
        if std::env::var_os("HORARIUM_WRITE_TYPES").is_some() {
            fs::create_dir_all(Path::new(&path).parent().expect("directory")).expect("mkdir");
            fs::write(&path, current).expect("write");
        }
        let committed = fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            committed, current,
            "ui/src/generated/{name}.ts is stale: regenerate it (see `the_generated_types_are_current` in today.rs)"
        );
    }

    #[test]
    fn the_generated_types_are_current() {
        let config = ts_rs::Config::default();
        check(
            "PermissionsView",
            &PermissionsView::export_to_string(&config).expect("export"),
        );
        check("Pane", &Pane::export_to_string(&config).expect("export"));
    }
}
