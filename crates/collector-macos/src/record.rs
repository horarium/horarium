#[cfg(any(test, target_os = "macos"))]
use horarium_collector_api::{Automation, PrivateUnknownBrowser, PrivateUnknownReason};
use serde::Serialize;
use url::Url;

/// One line of probe output: what was read about the focused window.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Record {
    pub bundle_id: Option<String>,
    pub app_name: Option<String>,
    pub window_title: Option<String>,
    pub document_path: Option<String>,
    pub url: Option<String>,
    /// Seconds since the last input from a person.
    pub idle_seconds: f64,
    /// Why a field above could not be read, for the P1 results table.
    pub errors: Vec<String>,
}

/// How the address of the active tab is read from a browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Browser {
    /// Apple Events, Safari's dictionary: `current tab` (`cTab`), `URL`
    /// (`pURL`) and the window `name` (`pnam`).
    Safari,
    /// Apple Events, Chrome's dictionary: `active tab` (`acTa`), `URL`
    /// (`b"URL "`, with the trailing space) and `mode` (`mode`).
    Chromium,
    /// The Accessibility tree: these have no scriptable address.
    Firefox,
}

/// Bundle identifiers the collector knows how to ask through Apple Events.
///
/// The events are hand-built in `apple_events` from the fixed four-character
/// codes named on [`Browser`]. Each one is a `getd` event of class `core`.
/// No `AppleScript` is built, and nothing read from the system is placed in an
/// event. Firefox is left out: it has no scriptable address.
///
/// A listed browser is not necessarily asked. Chromium is asked when the
/// focused window's privacy is not already known: a window remembered as
/// private, or as ordinary with a page address, is not asked again. Safari
/// is asked only when the policy records windows that may be private
/// (`UnknownPrivate::Record`) and Accessibility gave no page address. The
/// default `Withhold` never sends Safari an event. The permission report
/// lists Safari only for `Record`, the only policy that can send one, so a
/// screen does not prompt for a permission the active policy never uses.
pub fn scriptable_browsers() -> impl Iterator<Item = &'static str> {
    KNOWN
        .iter()
        .filter(|(kind, _)| *kind != Browser::Firefox)
        .map(|&(_, id)| id)
}

/// Identifiers for the Automation permission report under the active policy.
///
/// `ask_safari` says, for a Safari bundle identifier, whether the policy for it
/// is `UnknownPrivate::Record`. Safari is omitted where it is false, because
/// that policy never sends Safari an event.
/// Chromium stays in the report, because the collector can ask it. See
/// [`scriptable_browsers`].
// The collector module exists only on macOS; tests cover this list everywhere.
#[cfg(any(test, target_os = "macos"))]
pub(crate) fn reported_automation(
    ask_safari: impl Fn(&str) -> bool,
) -> impl Iterator<Item = &'static str> {
    scriptable_browsers()
        .filter(move |id| !matches!(browser(id), Some((Browser::Safari, _))) || ask_safari(id))
}

/// The installed browsers whose private windows cannot be detected, for the
/// permission report (ADR-0021).
///
/// - Safari and the Firefox family give no sign at all: [`NoSignal`].
/// - A Chromium browser tells, unless Automation is declined for it:
///   [`AutomationDeclined`]. The system can read Automation only while the
///   browser runs, so a closed one that the person opted in stays listed
///   ([`AutomationUnknown`]), and the opt-in does not vanish from the report
///   with the browser. With Automation granted or not yet asked, it is not
///   listed: an opt-in has no effect on it then.
///
/// `installed` and `automation` ask the system; `recorded` asks the running
/// policy. For a Chromium browser only `automation` is asked: it answers
/// [`Automation::NotInstalled`] for a browser that is not installed.
///
/// [`NoSignal`]: PrivateUnknownReason::NoSignal
/// [`AutomationDeclined`]: PrivateUnknownReason::AutomationDeclined
/// [`AutomationUnknown`]: PrivateUnknownReason::AutomationUnknown
// The collector module exists only on macOS; tests cover this list everywhere.
#[cfg(any(test, target_os = "macos"))]
pub(crate) fn private_unknown_browsers(
    installed: impl Fn(&str) -> bool,
    automation: impl Fn(&str) -> Automation,
    recorded: impl Fn(&str) -> bool,
) -> Vec<PrivateUnknownBrowser> {
    KNOWN
        .iter()
        .filter_map(|&(kind, bundle_id)| {
            let is_recorded = recorded(bundle_id);
            let reason = match kind {
                Browser::Safari | Browser::Firefox => {
                    installed(bundle_id).then_some(PrivateUnknownReason::NoSignal)?
                }
                Browser::Chromium => match automation(bundle_id) {
                    Automation::Denied => PrivateUnknownReason::AutomationDeclined,
                    Automation::Unknown if is_recorded => PrivateUnknownReason::AutomationUnknown,
                    _ => return None,
                },
            };
            Some(PrivateUnknownBrowser {
                bundle_id: bundle_id.to_owned(),
                reason,
                recorded: is_recorded,
            })
        })
        .collect()
}

/// `errAEEventNotPermitted`.
#[cfg(any(test, target_os = "macos"))]
pub(crate) const NOT_PERMITTED: i32 = -1743;
/// `errAEEventWouldRequireUserConsent`.
#[cfg(any(test, target_os = "macos"))]
const WOULD_REQUIRE_CONSENT: i32 = -1744;

/// The Automation state for the status of
/// `AEDeterminePermissionToAutomateTarget`.
///
/// The system reads the permission only while the browser runs and answers
/// `procNotFound` for a closed one. Every status other than the three named
/// here is [`Automation::Unknown`], which the permission report and the status
/// file read as "not running" (ADR-0021).
#[cfg(any(test, target_os = "macos"))]
pub(crate) fn automation_from_status(status: i32) -> Automation {
    match status {
        0 => Automation::Granted,
        NOT_PERMITTED => Automation::Denied,
        WOULD_REQUIRE_CONSENT => Automation::NotDetermined,
        _ => Automation::Unknown,
    }
}

/// The browsers by bundle identifier.
const KNOWN: &[(Browser, &str)] = &[
    (Browser::Safari, "com.apple.Safari"),
    (Browser::Safari, "com.apple.SafariTechnologyPreview"),
    (Browser::Chromium, "com.google.Chrome"),
    (Browser::Chromium, "com.google.Chrome.beta"),
    (Browser::Chromium, "com.google.Chrome.canary"),
    (Browser::Chromium, "org.chromium.Chromium"),
    (Browser::Chromium, "com.microsoft.edgemac"),
    (Browser::Chromium, "com.brave.Browser"),
    (Browser::Chromium, "com.vivaldi.Vivaldi"),
    (Browser::Chromium, "com.operasoftware.Opera"),
    (Browser::Chromium, "company.thebrowser.Browser"),
    (Browser::Firefox, "org.mozilla.firefox"),
    (Browser::Firefox, "org.mozilla.firefoxdeveloperedition"),
    (Browser::Firefox, "org.mozilla.nightly"),
    (Browser::Firefox, "app.zen-browser.zen"),
];

/// The browser behind a bundle identifier, if it is a known one.
///
/// The identifier is compared with the fixed list in this module. A match
/// means the collector can build that browser's Apple Event from the
/// four-character codes named on [`Browser`]. It does not mean the active
/// policy will send one: see [`scriptable_browsers`].
#[must_use]
pub fn browser(bundle_id: &str) -> Option<(Browser, &'static str)> {
    KNOWN.iter().copied().find(|&(_, id)| id == bundle_id)
}

/// Window text as it may be printed: control characters, which a terminal
/// could act on, become spaces; invisible format characters, which can reorder
/// what is shown (bidi overrides, direction marks), are removed; an empty
/// string is no value.
#[must_use]
pub fn text(raw: &str) -> Option<String> {
    let clean: String = raw
        .chars()
        .filter(|&c| !is_format(c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    (!clean.is_empty()).then_some(clean)
}

/// The Unicode format characters (category Cf) that can appear in window
/// titles: soft hyphen, the Arabic letter mark, zero-width and direction
/// marks, bidi embeddings, overrides and isolates, invisible operators and the
/// byte order mark. Not the full category: the rest (such as the tag
/// characters of flag emoji) cannot reorder text.
fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{61c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
    )
}

/// A page address as it may be printed: no credentials, query string or
/// fragment (§5, privacy during collection). An address that is neither a web
/// page nor a file is reduced to its scheme, because the rest of a `data:` or
/// `javascript:` URL is page content.
#[must_use]
pub fn web_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https" | "file") {
        return Some(format!("{}:", url.scheme()));
    }
    // These fail only for URLs that cannot carry credentials at all.
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);
    text(url.as_str())
}

/// The value of the `AXDocument` attribute as a path. Applications report a
/// `file:` URL, which becomes a plain path, or a page address, which is
/// cleaned like any other; anything else is kept as text.
#[must_use]
pub fn document_path(raw: &str) -> Option<String> {
    match Url::parse(raw) {
        Ok(url) if url.scheme() == "file" => match url.to_file_path() {
            Ok(path) => text(&path.to_string_lossy()),
            Err(()) => web_url(raw),
        },
        Ok(_) => web_url(raw),
        Err(_) => text(raw),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_is_one_json_line_with_every_field() {
        let record = Record {
            window_title: text("a\nb"),
            ..Record::default()
        };
        assert_eq!(
            serde_json::to_string(&record).unwrap(),
            r#"{"bundle_id":null,"app_name":null,"window_title":"a b","document_path":null,"url":null,"idle_seconds":0.0,"errors":[]}"#
        );
    }

    #[test]
    fn control_characters_do_not_reach_the_terminal() {
        assert_eq!(text("a\u{1b}[2J\u{9b}b").as_deref(), Some("a [2J b"));
        assert_eq!(text(""), None);
    }

    #[test]
    fn bidi_and_format_characters_are_removed() {
        assert_eq!(
            text("\u{2068}chat\u{2069}\u{200e} \u{202e}cod.exe").as_deref(),
            Some("chat cod.exe")
        );
        assert_eq!(text("\u{200f}\u{feff}"), None);
    }

    #[test]
    fn url_loses_credentials_query_and_fragment() {
        assert_eq!(
            web_url("https://user:pw@example.com/a/b?token=1#frag").as_deref(),
            Some("https://example.com/a/b")
        );
        assert_eq!(web_url("data:text/html,secret").as_deref(), Some("data:"));
        assert_eq!(web_url("not a url"), None);
    }

    #[test]
    fn document_is_a_path_or_a_clean_address() {
        assert_eq!(
            document_path("file:///Users/a/My%20Notes.txt").as_deref(),
            Some("/Users/a/My Notes.txt")
        );
        assert_eq!(
            document_path("https://example.com/p?q=1").as_deref(),
            Some("https://example.com/p")
        );
        assert_eq!(document_path("/tmp/x").as_deref(), Some("/tmp/x"));
    }

    #[test]
    fn browsers_are_matched_by_the_whole_identifier() {
        assert_eq!(
            browser("com.apple.Safari").map(|(kind, _)| kind),
            Some(Browser::Safari)
        );
        assert_eq!(
            browser("org.mozilla.firefox").map(|(kind, _)| kind),
            Some(Browser::Firefox)
        );
        assert_eq!(browser("com.apple.Safari\" to quit"), None);
    }

    #[test]
    fn withheld_policy_does_not_report_safari_automation() {
        let scriptable: Vec<_> = scriptable_browsers().collect();
        assert!(scriptable.contains(&"com.apple.Safari"));
        assert!(scriptable.contains(&"com.apple.SafariTechnologyPreview"));
        assert!(
            !scriptable
                .iter()
                .any(|id| matches!(browser(id), Some((Browser::Firefox, _))))
        );

        let withheld: Vec<_> = reported_automation(|_| false).collect();
        assert!(
            withheld
                .iter()
                .all(|id| !matches!(browser(id), Some((Browser::Safari, _))))
        );
        assert!(withheld.contains(&"com.google.Chrome"));
        assert!(withheld.contains(&"company.thebrowser.Browser"));

        let recorded: Vec<_> = reported_automation(|_| true).collect();
        assert_eq!(recorded, scriptable);
    }

    #[test]
    fn only_a_closed_browser_has_unknown_automation() {
        /// `procNotFound`.
        const PROC_NOT_FOUND: i32 = -600;
        assert_eq!(automation_from_status(PROC_NOT_FOUND), Automation::Unknown);
        for status in [0, NOT_PERMITTED, WOULD_REQUIRE_CONSENT] {
            assert_ne!(automation_from_status(status), Automation::Unknown);
        }
    }

    #[test]
    fn candidates_are_the_installed_browsers_without_a_private_signal() {
        let installed = |id: &str| id != "org.mozilla.nightly";
        let automation = |id: &str| match id {
            "com.brave.Browser" => Automation::Denied,
            "com.google.Chrome" => Automation::Granted,
            "com.microsoft.edgemac" => Automation::NotDetermined,
            "com.vivaldi.Vivaldi" => Automation::Unknown,
            _ => Automation::NotInstalled,
        };
        let found = private_unknown_browsers(installed, automation, |id| {
            id == "com.apple.Safari" || id == "com.vivaldi.Vivaldi"
        });
        let entry = |bundle_id: &str, reason, recorded| PrivateUnknownBrowser {
            bundle_id: bundle_id.to_owned(),
            reason,
            recorded,
        };
        let no_signal = PrivateUnknownReason::NoSignal;
        assert_eq!(
            found,
            [
                entry("com.apple.Safari", no_signal, true),
                entry("com.apple.SafariTechnologyPreview", no_signal, false),
                entry(
                    "com.brave.Browser",
                    PrivateUnknownReason::AutomationDeclined,
                    false
                ),
                // Not running, so Automation cannot be read; opted in.
                entry(
                    "com.vivaldi.Vivaldi",
                    PrivateUnknownReason::AutomationUnknown,
                    true
                ),
                entry("org.mozilla.firefox", no_signal, false),
                entry("org.mozilla.firefoxdeveloperedition", no_signal, false),
                entry("app.zen-browser.zen", no_signal, false),
            ]
        );
    }

    #[test]
    fn nothing_is_a_candidate_when_nothing_is_installed() {
        let found = private_unknown_browsers(|_| false, |_| Automation::NotInstalled, |_| true);
        assert_eq!(found, Vec::new());
    }

    #[test]
    fn one_opted_in_safari_is_reported_alone() {
        let reported: Vec<_> = reported_automation(|id| id == "com.apple.Safari").collect();
        assert!(reported.contains(&"com.apple.Safari"));
        assert!(!reported.contains(&"com.apple.SafariTechnologyPreview"));
        assert!(reported.contains(&"com.google.Chrome"));
    }
}
