//! Unit and property tests of the L0 activity builder.

use std::time::Duration;

use horarium_activities::{Activity, build};
use horarium_collector_api::{AppRef, Content, PresenceState, RawSpan, Signals, Timeline};
use horarium_model::{Span, Timestamp, UtcInstant, Zone};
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
    let activities = build(&spans);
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
    let activities = build(&[active(&z, 0, 100, "a"), second]);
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
    let activities = build(&[
        active(&z, 0, 100, "a"),
        active(&z, 100, 200, "b"),
        other_app,
    ]);
    assert_eq!(activities.len(), 3);
}

#[test]
fn a_gap_keeps_equal_spans_apart() {
    let z = zone(UTC);
    let activities = build(&[active(&z, 0, 100, "a"), active(&z, 101, 200, "a")]);
    assert_eq!(activities.len(), 2);
}

#[test]
fn a_span_across_local_midnight_becomes_two_activities_on_two_dates() {
    let z = zone("Europe/Madrid");
    // 2026-12-08 23:00 to 2026-12-09 01:00 local (UTC+1).
    let start = 1_796_767_200;
    let activities = build(&[active(&z, start, start + 7200, "a")]);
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
    let activities = build(&[
        active(&z, midnight - 100, midnight, "a"),
        active(&z, midnight, midnight + 100, "a"),
    ]);
    assert_eq!(activities.len(), 2);
}

#[test]
fn spans_in_another_zone_do_not_merge() {
    let utc = zone(UTC);
    let madrid = zone("Europe/Madrid");
    let activities = build(&[active(&utc, 0, 100, "a"), active(&madrid, 100, 200, "a")]);
    assert_eq!(activities.len(), 2);
}

#[test]
fn a_locked_or_asleep_span_yields_nothing() {
    let z = zone(UTC);
    let activities = build(&[
        raw(&z, 0, 100, PresenceState::Locked, None, 0),
        raw(&z, 100, 200, PresenceState::Asleep, None, 0),
    ]);
    assert_eq!(activities.len(), 0);
}

#[test]
#[cfg_attr(
    debug_assertions,
    should_panic(expected = "an active span without content")
)]
fn an_active_span_without_content_yields_nothing() {
    let z = zone(UTC);
    let activities = build(&[
        raw(&z, 0, 100, PresenceState::Active, None, 0),
        active(&z, 100, 200, "a"),
    ]);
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
    let activities = build(&[active(&z, 0, 100, "a"), with_url, with_document]);
    assert_eq!(activities.len(), 3);
    assert!(activities[1].url.is_some());
    assert!(activities[2].document.is_some());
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
        let activities = build(&spans);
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
        let first: Vec<Activity> = build(&spans);
        prop_assert_eq!(&first, &build(&shuffled));
        prop_assert_eq!(&first, &build(&spans));
    }
}
