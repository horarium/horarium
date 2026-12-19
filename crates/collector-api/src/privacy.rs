//! What is withheld before anything is recorded (architecture §5, "Privacy
//! during collection"; ADR-0012).

use std::path::PathBuf;

use horarium_catalog::{Catalog, Exclusions};
use url::Url;

use crate::{Input, ReportedState, Snapshot};

/// Sits between a [`Collector`](crate::Collector) and the
/// [`Coalescer`](crate::Coalescer).
///
/// A snapshot of a private window, an excluded application or an excluded site
/// becomes [`Input::Gap`], so that the previous span ends there. Every other
/// snapshot loses the parts of its addresses that must not be stored.
///
/// A site is recognized by an address: in `url`, in `document` or in the title.
/// A browser window whose address the collector could not read, and whose title
/// shows none, is not recognized.
#[derive(Debug)]
pub struct PrivacyFilter {
    catalog: Catalog,
    exclusions: Exclusions,
}

impl PrivacyFilter {
    /// The catalog says which query parameters of a site are kept.
    #[must_use]
    pub fn new(catalog: Catalog, exclusions: Exclusions) -> Self {
        Self {
            catalog,
            exclusions,
        }
    }

    /// The input to give to the coalescer in place of `input`.
    #[must_use]
    pub fn apply(&self, input: Input) -> Input {
        let Input::Snapshot(mut snapshot) = input else {
            return input;
        };
        // Nothing about the screen is recorded while locked or asleep, so the
        // time is kept whatever was in front, and the snapshot passes on
        // without any of it, the application included.
        if snapshot.state != ReportedState::Active {
            snapshot.app.bundle_id.clear();
            snapshot.app.name.clear();
            snapshot.window_title = None;
            snapshot.document = None;
            snapshot.url = None;
            snapshot.method_field = None;
            return Input::Snapshot(snapshot);
        }
        let gap = Input::Gap {
            at: snapshot.at.clone(),
            mono: snapshot.mono,
            idle_for: snapshot.idle_for,
        };
        if snapshot.private || self.exclusions.excludes_app(&snapshot.app.bundle_id) {
            return gap;
        }
        match self.scrub(&mut snapshot) {
            Ok(()) => Input::Snapshot(snapshot),
            Err(Excluded) => gap,
        }
    }

    fn scrub(&self, snapshot: &mut Snapshot) -> Result<(), Excluded> {
        if let Some(url) = snapshot.url.take() {
            snapshot.url = self.address(&url)?;
        }
        // Some browsers report the page address as the document.
        if let Some(document) = snapshot.document.take() {
            snapshot.document = match document_address(&document) {
                Some(url) => self
                    .address(&url)?
                    .map(|url| PathBuf::from(String::from(url))),
                None => Some(document),
            };
        }
        if let Some(title) = snapshot.window_title.take() {
            snapshot.window_title = Some(self.title(&title)?);
        }
        // The value of an extraction method is text from the window like the
        // title: an excluded host in it withholds the whole snapshot.
        if let Some(field) = snapshot.method_field.take() {
            snapshot.method_field = Some(self.title(&field)?);
        }
        Ok(())
    }

    /// The form of an address that may be stored.
    fn address(&self, url: &Url) -> Result<Option<Url>, Excluded> {
        self.check_hosts(url)?;
        Ok(match url.scheme() {
            "http" | "https" => self.catalog.sanitize_url(url.as_str()),
            "file" => {
                let mut url = url.clone();
                url.set_query(None);
                url.set_fragment(None);
                Some(url)
            }
            // The rest of a `data:` or `javascript:` address is page content,
            // and other schemes are not pages: only the scheme is kept.
            scheme => Url::parse(&format!("{scheme}:")).ok(),
        })
    }

    /// Looks at the host of the address and of any address it wraps, such as
    /// `view-source:https://…` or `blob:https://…`. One wrapped more than
    /// [`MAX_WRAPS`] times is withheld, which also bounds the work.
    fn check_hosts(&self, url: &Url) -> Result<(), Excluded> {
        let mut url = url.clone();
        for _ in 0..=MAX_WRAPS {
            if url
                .host_str()
                .is_some_and(|host| self.exclusions.excludes_host(host))
            {
                return Err(Excluded);
            }
            if !matches!(url.scheme(), "view-source" | "blob" | "filesystem") {
                return Ok(());
            }
            match Url::parse(url.path()) {
                Ok(inner) => url = inner,
                Err(_) => return Ok(()),
            }
        }
        Err(Excluded)
    }

    /// Removes credentials, query strings and fragments from the addresses in a
    /// title, with or without a scheme. Everything else stays as it was. No
    /// parameter is kept here: site patterns read `url`, never the title.
    fn title(&self, title: &str) -> Result<String, Excluded> {
        let mut clean = String::with_capacity(title.len());
        // The rest of the title is the content of a `data:` or `javascript:`
        // address: it is dropped, but still read for excluded hosts.
        let mut content = false;
        for piece in title.split_inclusive(char::is_whitespace) {
            let word = piece.trim_end_matches(char::is_whitespace);
            if content {
                self.word(word, &mut String::new())?;
                continue;
            }
            if let Some(end) = content_scheme(word) {
                self.word(word, &mut String::new())?;
                self.word(&word[..end], &mut clean)?;
                content = true;
                continue;
            }
            self.word(word, &mut clean)?;
            clean.push_str(&piece[word.len()..]);
        }
        Ok(clean)
    }

    /// One word of a title. It holds an address where a name is followed by
    /// `://`, or a host goes on as an address does: `example.com/…`,
    /// `localhost:3000/…`, `example.com?key=…`. Punctuation or other text may
    /// stand before it. A host written straight after a colon, as in
    /// `see:example.com`, is checked even if nothing follows it.
    fn word(&self, word: &str, clean: &mut String) -> Result<(), Excluded> {
        let last_equals = word.rfind('=');
        // `~/conf.d/todo#1.md` is a file, whatever its folders are called.
        let path = ["~/", "./", "../"]
            .iter()
            .any(|start| word.starts_with(start))
            || (word.starts_with('/') && !word.starts_with("//"));
        // The first `?` or `#` of the first address, or the end of the word if
        // there is none.
        let mut cut = None;
        let mut copied = 0;
        let mut at = 0;
        while let Some((start, mut end)) = next_name(word, at) {
            if cut.is_some_and(|cut| start >= cut) {
                break;
            }
            at = end;
            if word[end..].starts_with("://") {
                let authority_start = end + "://".len();
                let authority = &word[authority_start..];
                let authority =
                    &authority[..authority.find(['/', '?', '#']).unwrap_or(authority.len())];
                let host_start = authority_start + authority.rfind('@').map_or(0, |i| i + 1);
                clean.push_str(&word[copied..authority_start]);
                copied = host_start;
                at = host_start;
                if let Some((start, end)) = next_name(word, host_start)
                    && start == host_start
                {
                    self.check_title_host(&word[start..end])?;
                    at = end;
                }
            } else if !path && goes_on_as_address(word, start, &mut end, last_equals) {
                // `user:password@host/…`
                if word[copied..start].ends_with('@') {
                    let before = &word[copied..start - 1];
                    let from = before.rfind(['/', '(', '<', '"']).map_or(0, |i| i + 1);
                    let from = copied + from;
                    let punctuation = word[from..start].len()
                        - word[from..start]
                            .trim_start_matches(|c: char| !c.is_alphanumeric())
                            .len();
                    clean.push_str(&word[copied..from + punctuation]);
                    copied = start;
                }
                self.check_title_host(&word[start..end])?;
                at = end;
            } else {
                // `bank.example?session` may name a site, but `main.rs#L10`
                // is a file: the host is checked and the word is kept.
                // So may `see:bank.example`.
                if !path
                    && (word[..start].ends_with(':')
                        || names_host_before_parameter(word, start, end))
                {
                    self.check_title_host(&word[start..end])?;
                }
                continue;
            }
            if cut.is_none() {
                cut = Some(word[at..].find(['?', '#']).map_or(word.len(), |i| at + i));
            }
        }
        // A bare `?` or `#` carries nothing: `node.js/C#` stays whole.
        let end = cut
            .filter(|&cut| word[cut..].contains(char::is_alphanumeric))
            .unwrap_or(word.len());
        clean.push_str(&word[copied..end]);
        Ok(())
    }

    fn check_title_host(&self, host: &str) -> Result<(), Excluded> {
        let host = host.trim_matches(['.', '-', '_']);
        match Url::parse(&format!("https://{host}/")) {
            Ok(url) => self.check_hosts(&url),
            Err(_) => Ok(()),
        }
    }
}

/// How many `view-source:` or `blob:` layers are looked through.
const MAX_WRAPS: usize = 8;

/// The snapshot must not be recorded at all.
struct Excluded;

/// `document` as an address, unless it is a file system path: `/…`, a drive
/// path such as `C:\…`, whose letter would read as a scheme, or a relative
/// path that happens to contain a colon, such as `report:final.pdf`.
fn document_address(document: &std::path::Path) -> Option<Url> {
    let text = document.to_str()?;
    if text.starts_with('/') {
        return None;
    }
    let url = Url::parse(text).ok().filter(|url| url.scheme().len() > 1)?;
    // Judge the parsed form: `Url::parse` drops leading spaces and control
    // characters, which would shift an offset into `text`. A scheme without `//`
    // is an address when it is a wrapper or a known opaque scheme, or when the
    // rest could carry credentials, a query or a fragment (`ssh:user:pw@host`,
    // `slack:open?token=…`); any other `name:rest` is a relative path.
    let rest = &url.as_str()[url.scheme().len()..];
    let wrapper = matches!(
        url.scheme(),
        "data"
            | "javascript"
            | "view-source"
            | "blob"
            | "filesystem"
            | "about"
            | "mailto"
            | "tel"
            | "sms"
            | "facetime"
            | "facetime-audio"
            | "callto"
            | "magnet"
            | "news"
            | "urn"
            | "geo"
            | "sip"
            | "sips"
            | "xmpp"
            | "bitcoin"
    );
    (wrapper || rest.starts_with("://") || rest.contains(['?', '#', '@'])).then_some(url)
}

/// Where the scheme of a `data:` or `javascript:` address in `word` ends. One
/// inside a query or fragment does not count: that part is removed anyway.
fn content_scheme(word: &str) -> Option<usize> {
    // Browsers write the scheme in lowercase; `JavaScript:The` is prose, and so
    // are "Data: report" and "data:" before a plain word.
    let head = &word[..word.find(['?', '#']).unwrap_or(word.len())];
    let last_comma = word.rfind(',');
    ["data:", "javascript:"]
        .iter()
        .filter_map(|scheme| {
            head.match_indices(scheme).find_map(|(start, _)| {
                let end = start + scheme.len();
                let boundary = !head[..start].ends_with(|c: char| c.is_ascii_alphanumeric());
                let content = end < word.len()
                    && (*scheme == "javascript:" || last_comma.is_some_and(|comma| comma >= end));
                (boundary && content).then_some(end)
            })
        })
        .min()
}

/// The next run of characters from `from` that can name a host or a scheme, or
/// a bracketed IPv6 address. Any other `[` is punctuation.
fn next_name(word: &str, mut from: usize) -> Option<(usize, usize)> {
    // With the combining accents of a decomposed letter.
    let named =
        |c: char| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '\u{300}'..='\u{36f}');
    loop {
        let start = from + word[from..].find(|c: char| named(c) || c == '[')?;
        let rest = &word[start..];
        let Some(address) = rest.strip_prefix('[') else {
            let length = rest.find(|c: char| !named(c)).unwrap_or(rest.len());
            return Some((start, start + length));
        };
        let inside = address
            .find(|c: char| !(c.is_ascii_hexdigit() || c == ':' || c == '.'))
            .unwrap_or(address.len());
        if address[inside..].starts_with(']') && address[..inside].contains(':') {
            return Some((start, start + inside + 2));
        }
        from = start + 1;
    }
}

/// Whether the name at `start..end` looks like a host and is followed by `?`
/// or `#` and more text, as in `bank.example?session`.
fn names_host_before_parameter(word: &str, start: usize, end: usize) -> bool {
    let host = word[start..end].trim_matches(['.', '-', '_']);
    let after = &word[end..];
    (host.starts_with('[') || host.contains('.'))
        && after.starts_with(['?', '#'])
        && after[1..].contains(char::is_alphanumeric)
}

/// Whether the name at `start..end` is a host followed by what only an address
/// has. `end` moves past a port.
fn goes_on_as_address(
    word: &str,
    start: usize,
    end: &mut usize,
    last_equals: Option<usize>,
) -> bool {
    // Dots and dashes around a name are punctuation: `…example.com`.
    let host = word[start..*end].trim_matches(['.', '-', '_']);
    let mut after = &word[*end..];
    let mut port = false;
    if let Some(digits) = after.strip_prefix(':') {
        let rest = digits.trim_start_matches(|c: char| c.is_ascii_digit());
        if rest.len() < digits.len() {
            port = true;
            after = rest;
        }
    }
    let host_like = host.starts_with('[') || host.contains('.') || port || host == "localhost";
    let goes_on = after.starts_with('/')
        || (after.starts_with(['?', '#']) && last_equals.is_some_and(|at| at > *end));
    if host_like && goes_on {
        *end = word.len() - after.len();
        return true;
    }
    false
}
