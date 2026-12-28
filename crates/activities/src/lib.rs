//! Activities: the layer between raw spans and project assignments
//! (`docs/architecture.md` §7 "Layers").
//!
//! The crate is pure: it does no I/O (`docs/architecture.md` §12). The builder
//! takes a [`Catalog`] and derives, from the window title and the URL, the
//! cleaned title, the fields and the entity key (support levels L1 and L2,
//! §6 "Support levels"). Without a profile an activity is at level L0: the
//! application, the raw title, the document path and the URL as recorded.
//!
//! [`group`] collects activities by entity key, or by application when they
//! have none: the unit a decision is made on.
//!
//! The invariant it keeps (§7 "Invariants"): for every local date, the sum of
//! activity time equals the sum of the active raw spans as read.

mod group;

use std::collections::BTreeMap;
use std::path::PathBuf;

use horarium_catalog::{Catalog, Entity};
use horarium_collector_api::{AppRef, Content, PresenceState, RawSpan, Url};
use horarium_model::{EntityKey, Span};

pub use group::{Group, GroupKey, group};

/// A stretch of active time in front of one window.
///
/// An activity lies on one local date of its recording zone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    /// When, and in which recording zone. Never empty.
    pub span: Span,
    /// The application in front.
    pub app: AppRef,
    /// The title of the focused window, cleaned by the application profile:
    /// what the profile strips (an unread count, the application's name) is
    /// gone. The raw title when no profile claims the application. `None`
    /// when the window had no title, when the cleaned title is empty, or when
    /// a profile was given a title longer than
    /// [`MAX_INPUT_BYTES`](horarium_catalog::MAX_INPUT_BYTES).
    pub title: Option<String>,
    /// The path of the document in the window.
    pub document: Option<PathBuf>,
    /// The page address.
    pub url: Option<Url>,
    /// The fields the catalog extracted from the title and the URL. The site
    /// fields win where a name is in both. Empty when no profile matched.
    pub fields: BTreeMap<String, String>,
    /// The entity the activity is about, from the site profile if it has one,
    /// else from the application profile (ADR-0022). `None` when neither
    /// gives one.
    pub entity: Option<EntityKey>,
    /// The `id` of the application profile.
    pub app_profile: Option<String>,
    /// The `family` of the application profile, if it declares one.
    pub app_family: Option<String>,
    /// The site the URL belongs to: the first `hosts` entry of the matched
    /// site profile (a wildcard entry as its suffix). Never the host of the
    /// address itself.
    pub site_host: Option<String>,
}

/// What the catalog derives from one span's content.
struct Derived {
    title: Option<String>,
    fields: BTreeMap<String, String>,
    entity: Option<EntityKey>,
    app_profile: Option<String>,
    app_family: Option<String>,
    site_host: Option<String>,
}

fn derive(catalog: &Catalog, content: &Content) -> Derived {
    let raw_title = content.window_title.as_deref();
    let mut derived = Derived {
        title: raw_title
            .filter(|title| !title.is_empty())
            .map(str::to_owned),
        fields: BTreeMap::new(),
        entity: None,
        app_profile: None,
        app_family: None,
        site_host: None,
    };
    let mut app_entity = None;
    if let Some(profile) = catalog.app(&content.app.bundle_id, &content.app.name) {
        // A window without a title runs the profile on an empty one: the
        // title stays `None`, and nothing is extracted (a method value is
        // added only after a pattern matched).
        let extraction = profile.extract_with(
            raw_title.unwrap_or_default(),
            content.method_field.as_deref(),
        );
        derived.title = extraction.text.filter(|text| !text.is_empty());
        derived.fields = extraction.fields;
        derived.app_profile = Some(profile.id().to_owned());
        derived.app_family = profile.family().map(str::to_owned);
        app_entity = extraction
            .entity
            .and_then(|entity| key(profile.family().unwrap_or_else(|| profile.id()), &entity));
    }
    // `Some(key)` once a site profile gave an entity, even if it cannot be a
    // key: the span is about that site entity, so it must not fall back to the
    // application's one.
    let mut site_entity: Option<Option<EntityKey>> = None;
    if let Some((site, extraction)) = content
        .url
        .as_ref()
        .and_then(|url| catalog.extract_url(url.as_str()))
    {
        derived.fields.extend(extraction.fields);
        if let Some(host) = site.hosts().first() {
            let source = host.strip_prefix("*.").unwrap_or(host);
            derived.site_host = Some(source.to_owned());
            site_entity = extraction.entity.map(|entity| key(source, &entity));
        }
    }
    derived.entity = site_entity.unwrap_or(app_entity);
    derived
}

/// The key of an extracted entity, or `None` when a part is outside the
/// grammar of the stored form: no key, never a truncated one (ADR-0022).
fn key(source: &str, entity: &Entity) -> Option<EntityKey> {
    EntityKey::new(source, &entity.kind, &entity.id).ok()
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
            && self.title == next.title
            && self.document == next.document
            && self.url == next.url
            && self.fields == next.fields
            && self.entity == next.entity
            && self.app_profile == next.app_profile
            && self.app_family == next.app_family
            && self.site_host == next.site_host
    }
}

/// Builds the activities of spans as read, in any order, sorted by start.
///
/// The spans are those `store::read` returns after timeline resolution, so they
/// do not overlap, and every active span has content ([`RawSpan::content`] is
/// `None` only for locked and asleep spans, which the store schema enforces).
/// An active span without content is outside the contract and yields nothing.
/// Only [`PresenceState::Active`] spans become activities:
/// idle, locked and asleep time is dropped. A span that crosses a local
/// midnight of its recording zone is cut there. Two activities merge when the
/// first ends exactly where the second starts and they share the local date,
/// the zone, the application, the cleaned title, the fields, the entity, the
/// document and the URL, so spans whose raw titles differ only in what a
/// profile strips become one activity. The signals
/// and the timeline do not keep them apart, and a gap of any length does.
///
/// The spans must not overlap. Overlapping input is outside the contract: its
/// time is neither merged nor resolved, and the order of the result may follow
/// the order of the input.
#[must_use]
pub fn build(spans: &[RawSpan], catalog: &Catalog) -> Vec<Activity> {
    let mut pieces: Vec<Activity> = spans
        .iter()
        .filter(|raw| raw.state == PresenceState::Active)
        .filter_map(|raw| {
            debug_assert!(raw.content.is_some(), "an active span without content");
            raw.content.as_ref().map(|content| (&raw.span, content))
        })
        .flat_map(|(span, content)| {
            let derived = derive(catalog, content);
            span.split_at_midnights()
                .into_iter()
                .filter(|piece| piece.duration() > std::time::Duration::ZERO)
                .map(move |piece| Activity {
                    span: piece,
                    app: content.app.clone(),
                    title: derived.title.clone(),
                    document: content.document.clone(),
                    url: content.url.clone(),
                    fields: derived.fields.clone(),
                    entity: derived.entity.clone(),
                    app_profile: derived.app_profile.clone(),
                    app_family: derived.app_family.clone(),
                    site_host: derived.site_host.clone(),
                })
        })
        .collect();
    // Pieces of spans that do not overlap have distinct starts, so the start
    // alone orders them; the sort is stable for input outside the contract.
    pieces.sort_by_key(|activity| (activity.span.start().instant(), activity.span.end()));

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
