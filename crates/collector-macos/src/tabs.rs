//! What may be recorded about a browser window: the address of its active tab
//! and whether the window is private (`docs/architecture.md` §5).
//!
//! The address is passed on as read; the privacy filter strips it.

use horarium_collector_api::Url;

use crate::sampler::{AxFailure, UnknownPrivate, window_title};

/// Why an Apple Event gave nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AeFailure {
    /// `errAEEventNotPermitted` (-1743): Automation is declined.
    NotPermitted,
    /// No usable answer: a timeout (-1712, which is also what an open
    /// permission dialog gives), a property the browser does not have, or any
    /// other error.
    NoAnswer,
}

/// The questions about the front window of a browser, asked through Apple
/// Events. `pid` is the process whose window is in front, always one of a
/// scriptable browser of [`browser`](crate::browser): another process of the
/// same browser must not answer for it.
pub trait AppleEvents: Send + 'static {
    /// The `mode` of the front window of a Chromium-family browser:
    /// `normal` or `incognito`.
    ///
    /// # Errors
    ///
    /// The browser did not tell.
    fn window_mode(&mut self, pid: i32) -> Result<String, AeFailure>;

    /// The address of the active tab of the front window.
    ///
    /// # Errors
    ///
    /// The browser did not tell.
    fn tab_url(&mut self, pid: i32, safari: bool) -> Result<String, AeFailure>;

    /// The name of the front window, which in Safari is the title of its page.
    ///
    /// # Errors
    ///
    /// The browser did not tell.
    fn window_name(&mut self, pid: i32) -> Result<String, AeFailure>;
}

/// What a sample may say about a browser window.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Title and document, with the address if it is known.
    Shown(Option<Url>),
    /// A private window.
    Private,
    /// Nothing of the window: it is not known whether it is private.
    Withheld,
}

/// The mode of the last window that told it. One entry only: the mode of a
/// window never changes, but a long list could outlive its windows and take a
/// new private window for an old normal one.
pub(crate) struct Memory<W> {
    last: Option<(i32, W, bool)>,
}

impl<W> Default for Memory<W> {
    fn default() -> Self {
        Self { last: None }
    }
}

impl<W: PartialEq> Memory<W> {
    fn private(&self, pid: i32, window: &W) -> Option<bool> {
        self.last
            .as_ref()
            .filter(|(last_pid, last, _)| *last_pid == pid && last == window)
            .map(|&(.., private)| private)
    }
}

/// A Chromium-family window as Accessibility reports it.
pub(crate) struct Chromium<'a, W> {
    pub pid: i32,
    pub window: &'a W,
    /// `AXDocument`, which carries the page address whatever the window is.
    /// A failed read is not the same as a window without one: there may be a
    /// page to compare that was not seen.
    pub document: Result<Option<&'a str>, AxFailure>,
    pub unknown_private: UnknownPrivate,
    /// The window title, as Accessibility gives it. Used only for the
    /// incognito marker, and only while Automation is declined.
    pub title: Option<&'a str>,
}

/// What a Chromium-family browser puts in the title of an incognito window.
/// Page titles are untrusted: a page that carries a marker only gets itself
/// dropped, which is why the marker may mark a window private and never prove
/// it normal (ADR-0014). Chrome writes `(Incognito)`, Edge `(InPrivate)` and
/// Brave `(Private)`. The text is not localized, so a localized browser does
/// not match and stays undecided.
const INCOGNITO_MARKERS: [&str; 3] = ["(Incognito)", "(InPrivate)", "(Private)"];

fn incognito_title(title: Option<&str>) -> bool {
    title.is_some_and(|title| {
        INCOGNITO_MARKERS
            .iter()
            .any(|marker| title.contains(marker))
    })
}

/// Decides what may be recorded about `target`. `still_focused` says whether
/// the window is still the focused one after the browser has answered about its
/// front window: otherwise the answer may be about another window.
pub(crate) fn inspect<W: Clone + PartialEq, E: AppleEvents>(
    memory: &mut Memory<W>,
    events: &mut E,
    target: &Chromium<'_, W>,
    still_focused: impl FnOnce(&mut E) -> bool,
) -> Verdict {
    let remembered = memory.private(target.pid, target.window);
    let page = target.document.ok().flatten().and_then(web_address);
    match remembered {
        Some(true) => return Verdict::Private,
        Some(false) if page.is_some() => return Verdict::Shown(page),
        // Without the page a title would pass the exclusion of its site.
        Some(false) if target.document.is_err() => return Verdict::Withheld,
        _ => {}
    }
    match events.window_mode(target.pid) {
        // Declined: whether the window is private cannot be known, unless it
        // told before. The page still goes to the filter, which needs it to
        // exclude a site.
        Err(AeFailure::NotPermitted) => {
            if remembered != Some(false) && incognito_title(target.title) {
                return Verdict::Private;
            }
            let recorded =
                remembered == Some(false) || target.unknown_private == UnknownPrivate::Record;
            return if recorded && target.document.is_ok() {
                Verdict::Shown(page)
            } else {
                Verdict::Withheld
            };
        }
        Err(AeFailure::NoAnswer) => return Verdict::Withheld,
        Ok(mode) if mode != "normal" => {
            // Private wins even if the focus moved: that only withholds.
            if still_focused(events) {
                memory.last = Some((target.pid, target.window.clone(), true));
            }
            return Verdict::Private;
        }
        Ok(_) => {}
    }
    if target.document.is_err() {
        return Verdict::Withheld;
    }
    let tab = events
        .tab_url(target.pid, false)
        .ok()
        .and_then(|url| web_address(&url));
    // A title without any address would pass the exclusion of its site.
    if page.is_none() && tab.is_none() {
        return Verdict::Withheld;
    }
    // The front window of Apple Events must be the one Accessibility has
    // focused, or its mode says nothing about it.
    if let Some(page) = &page
        && !tab.as_ref().is_some_and(|tab| same_page(page, tab))
    {
        return Verdict::Withheld;
    }
    if !still_focused(events) {
        return Verdict::Withheld;
    }
    // Without a page to compare, the answer is good for this sample only.
    if page.is_some() {
        memory.last = Some((target.pid, target.window.clone(), false));
    }
    Verdict::Shown(page.or(tab))
}

/// The address of a Safari window whose `AXDocument` gives none, for a window
/// that is recorded although it may be private. Apple Events answer about the
/// front window: the address is used only if that window has the title of the
/// one Accessibility has focused, and the focus has not moved.
pub(crate) fn safari<E: AppleEvents>(
    events: &mut E,
    pid: i32,
    title: Option<&str>,
    still_focused: impl FnOnce(&mut E) -> bool,
) -> Verdict {
    let url = match events.tab_url(pid, true) {
        Ok(url) => web_address(&url),
        // Declined: titles are recorded without addresses.
        Err(AeFailure::NotPermitted) => return Verdict::Shown(None),
        // A title without its address would pass the exclusion of its site.
        Err(AeFailure::NoAnswer) => return Verdict::Withheld,
    };
    let name = events.window_name(pid).ok();
    let same_window = title
        .and_then(window_title)
        .is_some_and(|title| name.as_deref().and_then(window_title) == Some(title));
    if same_window && still_focused(events) {
        Verdict::Shown(url)
    } else {
        Verdict::Withheld
    }
}

/// `raw` as an address if it is that of a web page.
pub(crate) fn web_address(raw: &str) -> Option<Url> {
    Url::parse(raw)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

fn same_page(a: &Url, b: &Url) -> bool {
    let without_fragment = |url: &Url| {
        let mut url = url.clone();
        url.set_fragment(None);
        url
    };
    without_fragment(a) == without_fragment(b)
}
