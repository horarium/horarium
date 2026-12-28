//! Unit and property tests of the catalog-driven activity builder: the
//! cleaned title, fields and entity key at support levels L0, L1 and L2.

use std::sync::OnceLock;
use std::time::Duration;

use horarium_activities::{Activity, build};
use horarium_catalog::{Catalog, Kind, MAX_INPUT_BYTES, Source};
use horarium_collector_api::{AppRef, Content, PresenceState, RawSpan, Signals, Timeline};
use horarium_model::{EntityKey, Span, Timestamp, UtcInstant, Zone};
use proptest::prelude::*;

fn zone(name: &str) -> Zone {
    Zone::iana(name).expect("a zone")
}

fn instant(seconds: i64) -> UtcInstant {
    UtcInstant::from_second(seconds).expect("an instant")
}

fn content(app: &str, title: Option<&str>) -> Content {
    Content {
        app: AppRef {
            bundle_id: format!("com.example.{app}"),
            name: app.to_owned(),
        },
        window_title: title.map(str::to_owned),
        document: None,
        url: None,
        method_field: None,
        signals: Signals::default(),
    }
}

fn raw(
    zone: &Zone,
    start: i64,
    end: i64,
    state: PresenceState,
    content: Option<Content>,
    timeline: u32,
) -> RawSpan {
    RawSpan {
        span: Span::new(Timestamp::new(instant(start), zone.clone()), instant(end)).expect("span"),
        state,
        content,
        timeline: Timeline::new(timeline),
    }
}

fn active(zone: &Zone, start: i64, end: i64, title: &str) -> RawSpan {
    raw(
        zone,
        start,
        end,
        PresenceState::Active,
        Some(content("editor", Some(title))),
        0,
    )
}

const UTC: &str = "UTC";

#[test]
fn an_idle_span_between_equal_active_spans_keeps_them_apart() {
    let z = zone(UTC);
    let spans = [
        active(&z, 0, 100, "a"),
        raw(
            &z,
            100,
            200,
            PresenceState::Idle,
            Some(content("editor", Some("a"))),
            0,
        ),
        active(&z, 200, 300, "a"),
    ];
    let activities = build(&spans, &empty());
    assert_eq!(activities.len(), 2);
    assert_eq!(activities[0].span.end(), instant(100));
    assert_eq!(activities[1].span.start().instant(), instant(200));
}

#[test]
fn adjacent_equal_spans_on_different_timelines_merge() {
    let z = zone(UTC);
    let mut second = active(&z, 100, 200, "a");
    second.timeline = Timeline::new(1);
    second.content.as_mut().expect("content").signals.call = true;
    let activities = build(&[active(&z, 0, 100, "a"), second], &empty());
    assert_eq!(activities.len(), 1);
    assert_eq!(activities[0].span.start().instant(), instant(0));
    assert_eq!(activities[0].span.end(), instant(200));
}

#[test]
fn adjacent_spans_with_another_title_or_app_stay_apart() {
    let z = zone(UTC);
    let other_app = raw(
        &z,
        200,
        300,
        PresenceState::Active,
        Some(content("browser", Some("b"))),
        0,
    );
    let activities = build(
        &[
            active(&z, 0, 100, "a"),
            active(&z, 100, 200, "b"),
            other_app,
        ],
        &empty(),
    );
    assert_eq!(activities.len(), 3);
}

#[test]
fn a_gap_keeps_equal_spans_apart() {
    let z = zone(UTC);
    let activities = build(
        &[active(&z, 0, 100, "a"), active(&z, 101, 200, "a")],
        &empty(),
    );
    assert_eq!(activities.len(), 2);
}

#[test]
fn a_span_across_local_midnight_becomes_two_activities_on_two_dates() {
    let z = zone("Europe/Madrid");
    // 2026-12-08 23:00 to 2026-12-09 01:00 local (UTC+1).
    let start = 1_796_767_200;
    let activities = build(&[active(&z, start, start + 7200, "a")], &empty());
    assert_eq!(activities.len(), 2);
    assert_ne!(
        activities[0].span.local_date(),
        activities[1].span.local_date()
    );
    assert_eq!(
        activities[0].span.end(),
        activities[1].span.start().instant()
    );
}

#[test]
fn equal_spans_either_side_of_midnight_do_not_merge() {
    let z = zone(UTC);
    let midnight = 86_400 * 20_000;
    let activities = build(
        &[
            active(&z, midnight - 100, midnight, "a"),
            active(&z, midnight, midnight + 100, "a"),
        ],
        &empty(),
    );
    assert_eq!(activities.len(), 2);
}

#[test]
fn spans_in_another_zone_do_not_merge() {
    let utc = zone(UTC);
    let madrid = zone("Europe/Madrid");
    let activities = build(
        &[active(&utc, 0, 100, "a"), active(&madrid, 100, 200, "a")],
        &empty(),
    );
    assert_eq!(activities.len(), 2);
}

#[test]
fn a_locked_or_asleep_span_yields_nothing() {
    let z = zone(UTC);
    let activities = build(
        &[
            raw(&z, 0, 100, PresenceState::Locked, None, 0),
            raw(&z, 100, 200, PresenceState::Asleep, None, 0),
        ],
        &empty(),
    );
    assert_eq!(activities.len(), 0);
}

#[test]
#[cfg_attr(
    debug_assertions,
    should_panic(expected = "an active span without content")
)]
fn an_active_span_without_content_yields_nothing() {
    let z = zone(UTC);
    let activities = build(
        &[
            raw(&z, 0, 100, PresenceState::Active, None, 0),
            active(&z, 100, 200, "a"),
        ],
        &empty(),
    );
    assert_eq!(activities.len(), 1);
    assert_eq!(activities[0].span.start().instant(), instant(100));
}

#[test]
fn document_and_url_keep_spans_apart() {
    let z = zone(UTC);
    let mut with_url = active(&z, 100, 200, "a");
    with_url.content.as_mut().expect("content").url =
        Some("https://example.com/".parse().expect("a url"));
    let mut with_document = active(&z, 200, 300, "a");
    with_document.content.as_mut().expect("content").document = Some("/tmp/a.txt".into());
    // The last span differs from the one before it in the document only.
    with_document.content.as_mut().expect("content").url =
        with_url.content.as_ref().expect("content").url.clone();
    let activities = build(
        &[active(&z, 0, 100, "a"), with_url, with_document],
        &empty(),
    );
    assert_eq!(activities.len(), 3);
    assert!(activities[1].url.is_some());
    assert!(activities[2].document.is_some());
}

const SLACK: &str = "id: slack
bundle_ids: [com.example.slack]
category: communication
title:
  strip:
    - '^\\(\\d+\\) '
    - ' - Slack$'
  patterns:
    - '^(?P<conversation>.+) - (?P<workspace>.+)$'
entity: { kind: conversation, from: '{conversation}@{workspace}' }
examples:
  - title: '(3) general - Acme - Slack'
    expect: { conversation: general, workspace: Acme }
";

const EDITORS: &str = "id: editors
family: editors
bundle_ids: [com.example.editors]
category: development
title:
  patterns:
    - '^(?P<file>t\\d) - (?P<project>.+)$'
    - '^(?P<file>t\\d)$'
entity: { kind: workspace, from: '{file}' }
examples:
  - title: 't1'
    expect: { file: t1 }
  - title: 't1 - shop'
    expect: { file: t1, project: shop }
";

const EDITOR: &str = "id: editor
family: editors
bundle_ids: [com.example.editor]
examples:
  - title: 't2'
    expect: { file: t2 }
";

const BROWSER: &str = "id: browser
bundle_ids: [com.example.browser]
category: browsers
title:
  strip:
    - ' - Browser$'
  patterns:
    - '^(?P<page>.+)$'
examples:
  - title: 'Roadmap - Browser'
    expect: { page: Roadmap }
";

/// An app profile on the browser's bundle that yields an entity from the
/// title, so that a span with a [`SITE`] URL gets an entity from both.
const BROWSER_EDITORS: &str = "id: browser-editors
bundle_ids: [com.example.browser]
category: development
title:
  patterns:
    - '^(?P<file>t\\d)$'
entity: { kind: workspace, from: '{file}' }
examples:
  - title: 't1'
    expect: { file: t1 }
";

const SITE: &str = "hosts: [docs.example.com, www.docs.example.com]
category: documents
url:
  patterns:
    - '^/d/(?P<doc>[a-z0-9]+)(?:/|$)'
entity: { kind: document, from: '{doc}' }
examples:
  - url: 'https://docs.example.com/d/abc123/edit'
    expect: { doc: abc123 }
";

fn load(files: &[(Kind, &str, &str)]) -> Catalog {
    let sources: Vec<Source<'_>> = files
        .iter()
        .map(|&(kind, path, text)| Source { kind, path, text })
        .collect();
    Catalog::load(&sources).expect("a catalog")
}

/// A synthetic catalog: the tests do not depend on the shipped `catalog/`.
fn catalog() -> Catalog {
    load(&[
        (Kind::App, "slack.yaml", SLACK),
        (Kind::App, "editors.yaml", EDITORS),
        (Kind::App, "editor.yaml", EDITOR),
        (Kind::App, "browser.yaml", BROWSER),
        (Kind::Site, "docs.example.com.yaml", SITE),
    ])
}

/// [`catalog`], parsed once for the property tests.
fn shared_catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(catalog)
}

fn empty() -> Catalog {
    load(&[])
}

fn span_of(app: &str, title: Option<&str>, url: Option<&str>) -> Content {
    let mut content = content(app, title);
    content.url = url.map(|url| url.parse().expect("a url"));
    content
}

fn one(z: &Zone, start: i64, end: i64, content: Content) -> RawSpan {
    raw(z, start, end, PresenceState::Active, Some(content), 0)
}

#[test]
fn titles_that_differ_only_in_what_the_profile_strips_become_one_activity() {
    let z = zone(UTC);
    let spans = [
        one(
            &z,
            0,
            100,
            span_of("slack", Some("(3) general - Acme - Slack"), None),
        ),
        one(
            &z,
            100,
            200,
            span_of("slack", Some("(4) general - Acme - Slack"), None),
        ),
    ];
    let activities = build(&spans, &catalog());
    assert_eq!(activities.len(), 1);
    let activity = &activities[0];
    assert_eq!(activity.span.end(), instant(200));
    assert_eq!(activity.title.as_deref(), Some("general - Acme"));
    assert_eq!(activity.fields["conversation"], "general");
    assert_eq!(activity.fields["workspace"], "Acme");
    assert_eq!(
        activity.entity,
        Some(EntityKey::new("slack", "conversation", "general@Acme").expect("a key"))
    );
    assert_eq!(activity.app_profile.as_deref(), Some("slack"));
    assert_eq!(activity.app_family, None);
    assert_eq!(activity.site_host, None);
}

#[test]
fn another_conversation_stays_apart() {
    let z = zone(UTC);
    let spans = [
        one(
            &z,
            0,
            100,
            span_of("slack", Some("(3) general - Acme - Slack"), None),
        ),
        one(
            &z,
            100,
            200,
            span_of("slack", Some("(3) random - Acme - Slack"), None),
        ),
    ];
    assert_eq!(build(&spans, &catalog()).len(), 2);
}

#[test]
fn a_site_profile_adds_its_entity_and_fields_to_the_title_fields() {
    let z = zone(UTC);
    let spans = [one(
        &z,
        0,
        100,
        span_of(
            "browser",
            Some("Roadmap - Browser"),
            Some("https://www.docs.example.com/d/abc123/edit"),
        ),
    )];
    let activities = build(&spans, &catalog());
    assert_eq!(activities.len(), 1);
    let activity = &activities[0];
    assert_eq!(activity.fields["page"], "Roadmap");
    assert_eq!(activity.fields["doc"], "abc123");
    assert_eq!(
        activity.entity,
        Some(EntityKey::new("docs.example.com", "document", "abc123").expect("a key"))
    );
    assert_eq!(activity.site_host.as_deref(), Some("docs.example.com"));
    assert_eq!(activity.title.as_deref(), Some("Roadmap"));
    assert_eq!(
        activity.url,
        Some(
            "https://www.docs.example.com/d/abc123/edit"
                .parse()
                .expect("a url")
        )
    );
}

#[test]
fn a_site_field_wins_over_a_title_field_of_the_same_name() {
    let site = SITE
        .replace("<doc>", "<page>")
        .replace("{doc}", "{page}")
        .replace("doc: abc123", "page: abc123");
    let catalog = load(&[
        (Kind::App, "browser.yaml", BROWSER),
        (Kind::Site, "docs.example.com.yaml", &site),
    ]);
    let z = zone(UTC);
    let spans = [one(
        &z,
        0,
        100,
        span_of(
            "browser",
            Some("Roadmap - Browser"),
            Some("https://docs.example.com/d/abc123"),
        ),
    )];
    let activities = build(&spans, &catalog);
    assert_eq!(activities[0].fields["page"], "abc123");
}

#[test]
fn a_site_entity_that_is_not_a_valid_key_does_not_fall_back_to_the_app_entity() {
    let catalog = load(&[
        (Kind::App, "browser-editors.yaml", BROWSER_EDITORS),
        (Kind::Site, "docs.example.com.yaml", SITE),
    ]);
    let z = zone(UTC);
    // A document id over the 1024 bytes of an entity id (ADR-0022).
    let url = format!("https://docs.example.com/d/{}", "a".repeat(2000));
    let spans = [one(&z, 0, 100, span_of("browser", Some("t1"), Some(&url)))];
    let activities = build(&spans, &catalog);
    assert_eq!(activities[0].fields["file"], "t1");
    assert_eq!(activities[0].entity, None);
}

#[test]
fn a_site_entity_wins_over_the_app_entity() {
    let catalog = load(&[
        (Kind::App, "browser-editors.yaml", BROWSER_EDITORS),
        (Kind::Site, "docs.example.com.yaml", SITE),
    ]);
    let z = zone(UTC);
    let spans = [one(
        &z,
        0,
        100,
        span_of(
            "browser",
            Some("t1"),
            Some("https://docs.example.com/d/abc123"),
        ),
    )];
    let activities = build(&spans, &catalog);
    assert_eq!(activities[0].fields["file"], "t1");
    assert_eq!(
        activities[0].entity,
        Some(EntityKey::new("docs.example.com", "document", "abc123").expect("a key"))
    );
}

#[test]
fn a_wildcard_site_host_is_recorded_and_keyed_by_its_suffix() {
    let site = "hosts: ['*.tracker.example']
category: tasks
url:
  patterns:
    - '^/issue/(?P<number>\\d+)$'
entity: { kind: task, from: '{subdomain}/{number}' }
examples:
  - url: 'https://acme.tracker.example/issue/7'
    expect: { number: '7', subdomain: acme }
";
    let catalog = load(&[(Kind::Site, "tracker.yaml", site)]);
    let z = zone(UTC);
    let spans = [one(
        &z,
        0,
        100,
        span_of(
            "browser",
            None,
            Some("https://acme.tracker.example/issue/7"),
        ),
    )];
    let activities = build(&spans, &catalog);
    assert_eq!(activities[0].site_host.as_deref(), Some("tracker.example"));
    assert_eq!(
        activities[0].entity,
        Some(EntityKey::new("tracker.example", "task", "acme/7").expect("a key"))
    );
}

#[test]
fn the_app_entity_stands_when_the_site_gives_none() {
    let z = zone(UTC);
    // The page is outside the site's pattern, so the site gives no entity.
    let spans = [one(
        &z,
        0,
        100,
        span_of(
            "editor",
            Some("t1 - shop"),
            Some("https://docs.example.com/home"),
        ),
    )];
    let activities = build(&spans, &catalog());
    assert_eq!(
        activities[0].entity,
        Some(EntityKey::new("editors", "workspace", "t1").expect("a key"))
    );
    assert_eq!(activities[0].app_family.as_deref(), Some("editors"));
    assert_eq!(activities[0].site_host.as_deref(), Some("docs.example.com"));
}

#[test]
fn an_application_without_a_profile_keeps_its_raw_title() {
    let z = zone(UTC);
    let spans = [one(
        &z,
        0,
        100,
        span_of("notes", Some("(3) draft - Slack"), None),
    )];
    let activities = build(&spans, &catalog());
    assert_eq!(activities.len(), 1);
    assert_eq!(activities[0].title.as_deref(), Some("(3) draft - Slack"));
    assert!(activities[0].fields.is_empty());
    assert_eq!(activities[0].entity, None);
    assert_eq!(activities[0].app_profile, None);
}

#[test]
fn an_empty_title_without_a_profile_is_none() {
    let z = zone(UTC);
    let spans = [one(&z, 0, 100, span_of("notes", Some(""), None))];
    let activities = build(&spans, &catalog());
    assert_eq!(activities[0].title, None);
}

#[test]
fn a_window_without_a_title_has_none() {
    let z = zone(UTC);
    let spans = [one(&z, 0, 100, span_of("slack", None, None))];
    let activities = build(&spans, &catalog());
    assert_eq!(activities[0].title, None);
    assert!(activities[0].fields.is_empty());
    assert_eq!(activities[0].entity, None);
}

#[test]
fn a_title_over_the_limit_gives_no_fields_and_no_key_and_the_activity_stays() {
    let z = zone(UTC);
    let long = format!("general - {} - Slack", "w".repeat(MAX_INPUT_BYTES));
    let spans = [one(&z, 0, 100, span_of("slack", Some(&long), None))];
    let activities = build(&spans, &catalog());
    assert_eq!(activities.len(), 1);
    assert_eq!(activities[0].span.end(), instant(100));
    assert_eq!(activities[0].title, None);
    assert!(activities[0].fields.is_empty());
    assert_eq!(activities[0].entity, None);
    assert_eq!(activities[0].app_profile.as_deref(), Some("slack"));
}

#[test]
fn an_entity_outside_the_key_grammar_gives_no_key() {
    // A control character is outside the grammar of an id (ADR-0022).
    let z = zone(UTC);
    let spans = [one(
        &z,
        0,
        100,
        span_of("slack", Some("gen\u{7}eral - Acme - Slack"), None),
    )];
    let activities = build(&spans, &catalog());
    assert_eq!(activities[0].fields["conversation"], "gen\u{7}eral");
    assert_eq!(activities[0].entity, None);
}

#[test]
fn shipped_family_profiles_keep_their_prefix_and_give_keys_that_round_trip() {
    // These profiles share a family source and keep a prefix in `from`
    // (ADR-0022), so a Pages and a Numbers document of one name stay apart.
    let catalog = load(&[
        (
            Kind::App,
            "catalog/apps/iwork.yaml",
            include_str!("../../../catalog/apps/iwork.yaml"),
        ),
        (
            Kind::App,
            "catalog/apps/numbers.yaml",
            include_str!("../../../catalog/apps/numbers.yaml"),
        ),
        (
            Kind::App,
            "catalog/apps/microsoft-office.yaml",
            include_str!("../../../catalog/apps/microsoft-office.yaml"),
        ),
        (
            Kind::App,
            "catalog/apps/excel.yaml",
            include_str!("../../../catalog/apps/excel.yaml"),
        ),
    ]);
    let z = zone(UTC);
    let cases = [
        (
            "com.apple.iWork.Pages",
            "Plan.pages — Edited",
            "iwork:document:pages:Plan",
        ),
        (
            "com.apple.iWork.Numbers",
            "Plan.numbers",
            "iwork:document:numbers:Plan",
        ),
        (
            "com.microsoft.Word",
            "Plan.docx [Compatibility Mode]",
            "microsoft-office:document:word:Plan",
        ),
        (
            "com.microsoft.Excel",
            "Plan.xlsx - Saved",
            "microsoft-office:document:excel:Plan",
        ),
    ];
    for (bundle_id, title, expected) in cases {
        let mut shown = content("app", Some(title));
        shown.app.bundle_id = bundle_id.to_owned();
        let activities = build(&[one(&z, 0, 100, shown)], &catalog);
        let key = activities[0].entity.clone().expect("a key");
        assert_eq!(key.to_string(), expected, "{bundle_id}");
        assert_eq!(key.to_string().parse::<EntityKey>(), Ok(key), "{bundle_id}");
    }
}

/// One generated span: a gap before it, its length, and what it shows.
#[derive(Clone, Debug)]
struct Piece {
    gap: u32,
    length: u16,
    state: PresenceState,
    title: u8,
    timeline: u8,
    /// The zone from this piece on; `None` keeps the zone of the one before.
    zone: Option<Zone>,
}

fn piece() -> impl Strategy<Value = Piece> {
    (
        prop_oneof![3 => Just(0u32), 1 => 1..5000u32, 1 => 20_000..90_000u32],
        1..30_000u16,
        prop_oneof![
            4 => Just(PresenceState::Active),
            1 => Just(PresenceState::Idle),
            1 => Just(PresenceState::Locked),
            1 => Just(PresenceState::Asleep),
        ],
        0..3u8,
        0..2u8,
        prop_oneof![4 => Just(None), 1 => zone_choice().prop_map(Some)],
    )
        .prop_map(|(gap, length, state, title, timeline, zone)| Piece {
            gap,
            length,
            state,
            title,
            timeline,
            zone,
        })
}

fn zone_choice() -> impl Strategy<Value = Zone> {
    prop_oneof![
        Just(zone(UTC)),
        Just(zone("Europe/Madrid")),
        Just(zone("America/St_Johns")),
        Just(Zone::fixed(5 * 3600 + 1800).expect("a zone")),
    ]
}

fn spans() -> impl Strategy<Value = Vec<RawSpan>> {
    (
        zone_choice(),
        // Half a day before 2026-03-29, when Madrid changes to summer time,
        // and before an ordinary December midnight. The gaps and lengths carry
        // many sequences across midnight.
        prop_oneof![
            Just(1_774_742_400i64 - 40_000),
            Just(1_796_688_000i64 - 40_000)
        ],
        prop::collection::vec(piece(), 0..24),
    )
        .prop_map(|(zone, origin, pieces)| {
            let mut at = origin;
            let mut spans = Vec::new();
            let mut zone = zone;
            for p in pieces {
                if let Some(next) = p.zone {
                    zone = next;
                }
                at += i64::from(p.gap);
                let end = at + i64::from(p.length);
                let content = match p.state {
                    PresenceState::Locked | PresenceState::Asleep => None,
                    _ => Some(content("editor", Some(&format!("t{}", p.title)))),
                };
                spans.push(raw(&zone, at, end, p.state, content, u32::from(p.timeline)));
                at = end;
            }
            spans
        })
}

fn per_date(spans: impl Iterator<Item = Span>) -> std::collections::BTreeMap<String, Duration> {
    let mut sums = std::collections::BTreeMap::new();
    for span in spans {
        for piece in span.split_at_midnights() {
            *sums
                .entry(format!("{:?}/{}", piece.zone(), piece.local_date()))
                .or_insert(Duration::ZERO) += piece.duration();
        }
    }
    sums
}

proptest! {
    #[test]
    fn the_time_of_a_day_is_the_active_time_as_read(spans in spans()) {
        let activities = build(&spans, shared_catalog());
        let expected = per_date(
            spans
                .iter()
                .filter(|raw| raw.state == PresenceState::Active)
                .map(|raw| raw.span.clone()),
        );
        let actual = per_date(activities.iter().map(|a| a.span.clone()));
        prop_assert_eq!(expected, actual);
        for activity in &activities {
            prop_assert_eq!(activity.span.split_at_midnights().len(), 1);
            prop_assert!(activity.span.duration() > Duration::ZERO);
        }
        for pair in activities.windows(2) {
            prop_assert!(pair[0].span.end() <= pair[1].span.start().instant());
        }
    }

    #[test]
    fn the_result_does_not_depend_on_the_input_order(
        (spans, shuffled) in spans().prop_flat_map(|s| {
            let copy = s.clone();
            (Just(s), Just(copy).prop_shuffle())
        })
    ) {
        let first: Vec<Activity> = build(&spans, shared_catalog());
        prop_assert_eq!(&first, &build(&shuffled, shared_catalog()));
        prop_assert_eq!(&first, &build(&spans, shared_catalog()));
    }
}
