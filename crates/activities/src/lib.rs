//! Activities: the layer between raw spans and project assignments
//! (`docs/architecture.md` §7 "Layers").
//!
//! The crate is pure: it does no I/O (`docs/architecture.md` §12). This first
//! builder is catalog-free, so every activity is at support level L0 (§6
//! "Support levels"): it knows the application, the window title, the document
//! and the URL, and nothing the catalog could add.
//!
//! The invariant it keeps (§7 "Invariants"): for every local date, the sum of
//! activity time equals the sum of the active raw spans as read.

use std::path::PathBuf;

use horarium_collector_api::{AppRef, PresenceState, RawSpan, Url};
use horarium_model::Span;

/// A stretch of active time in front of one window.
///
/// An activity lies on one local date of its recording zone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    /// When, and in which recording zone. Never empty.
    pub span: Span,
    /// The application in front.
    pub app: AppRef,
    /// The title of the focused window.
    pub window_title: Option<String>,
    /// The path of the document in the window.
    pub document: Option<PathBuf>,
    /// The page address.
    pub url: Option<Url>,
}

impl Activity {
    /// Whether `next` continues this activity: it starts exactly where this one
    /// ends, on the same local date, in the same zone and in front of the same
    /// window.
    fn continues_with(&self, next: &Self) -> bool {
        self.span.end() == next.span.start().instant()
            && self.span.zone() == next.span.zone()
            && self.span.local_date() == next.span.local_date()
            && self.app == next.app
            && self.window_title == next.window_title
            && self.document == next.document
            && self.url == next.url
    }
}

/// Builds the activities of spans as read, in any order, sorted by start.
///
/// The spans are those `store::read` returns after timeline resolution, so they
/// do not overlap. Only [`PresenceState::Active`] spans become activities:
/// idle, locked and asleep time is dropped. A span that crosses a local
/// midnight of its recording zone is cut there. Two activities merge when the
/// first ends exactly where the second starts and they share the zone, the
/// application, the title, the document and the URL. The signals and the
/// timeline do not keep them apart, and a gap of any length does.
///
/// The spans must not overlap. Overlapping input is outside the contract: its
/// time is neither merged nor resolved, and the order of the result may follow
/// the order of the input.
#[must_use]
pub fn build(spans: &[RawSpan]) -> Vec<Activity> {
    let mut pieces: Vec<Activity> = spans
        .iter()
        .filter(|raw| raw.state == PresenceState::Active)
        .filter_map(|raw| raw.content.as_ref().map(|content| (&raw.span, content)))
        .flat_map(|(span, content)| {
            span.split_at_midnights()
                .into_iter()
                .filter(|piece| piece.duration() > std::time::Duration::ZERO)
                .map(|piece| Activity {
                    span: piece,
                    app: content.app.clone(),
                    window_title: content.window_title.clone(),
                    document: content.document.clone(),
                    url: content.url.clone(),
                })
        })
        .collect();
    pieces.sort_by_cached_key(|activity| {
        (
            activity.span.start().instant(),
            activity.span.end(),
            activity.app.bundle_id.clone(),
            activity.app.name.clone(),
            activity.window_title.clone(),
            activity.document.clone(),
            activity.url.as_ref().map(Url::to_string),
        )
    });

    let mut activities: Vec<Activity> = Vec::with_capacity(pieces.len());
    for piece in pieces {
        match activities.last_mut() {
            Some(last) if last.continues_with(&piece) => {
                if let Ok(merged) = Span::new(last.span.start(), piece.span.end()) {
                    last.span = merged;
                } else {
                    // `continues_with` puts the end of `piece` after the start
                    // of `last`, so this is unreachable. Keep the time anyway.
                    debug_assert!(false, "merged span ends before it starts");
                    activities.push(piece);
                }
            }
            _ => activities.push(piece),
        }
    }
    activities
}
