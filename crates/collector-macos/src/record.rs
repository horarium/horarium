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
    /// Apple Events, Safari's dictionary.
    Safari,
    /// Apple Events, Chrome's dictionary.
    Chromium,
    /// The Accessibility tree: these have no scriptable address.
    Firefox,
}

/// The browsers whose active tab is asked for through Apple Events, by bundle
/// identifier.
pub fn scriptable_browsers() -> impl Iterator<Item = &'static str> {
    KNOWN
        .iter()
        .filter(|(kind, _)| *kind != Browser::Firefox)
        .map(|&(_, id)| id)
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
/// Apple Events scripts are built only for the identifiers listed here, so no
/// text from the system ends up in a script.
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
}
