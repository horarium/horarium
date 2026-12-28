//! Unit and property tests of the grouping of activities.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use horarium_activities::{Activity, Group, GroupKey, group};
use horarium_collector_api::AppRef;
use horarium_model::{EntityKey, Span, Timestamp, UtcInstant, Zone};
use proptest::prelude::*;

fn activity(app: &str, entity: Option<&str>, start: i64, length: i64) -> Activity {
    let zone = Zone::iana("UTC").expect("a zone");
    let at = |seconds| UtcInstant::from_second(seconds).expect("an instant");
    Activity {
        span: Span::new(Timestamp::new(at(start), zone), at(start + length)).expect("a span"),
        app: AppRef {
            bundle_id: format!("com.example.{app}"),
            name: app.to_owned(),
        },
        title: Some(format!("t{start}")),
        document: None,
        url: None,
        fields: BTreeMap::new(),
        entity: entity.map(|text| text.parse().expect("a key")),
        app_profile: None,
        app_family: None,
        site_host: None,
    }
}

fn key(text: &str) -> GroupKey {
    GroupKey::Entity(text.parse::<EntityKey>().expect("a key"))
}

fn secs(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

#[test]
fn no_activities_give_no_groups() {
    assert_eq!(group(&[]).len(), 0);
}

#[test]
fn the_same_key_with_different_titles_is_one_group() {
    let activities = [
        activity("git", Some("github.com:repo:acme/shop"), 0, 10),
        activity("git", Some("github.com:repo:acme/shop"), 100, 20),
    ];
    let groups = group(&activities);
    assert_eq!(
        groups,
        [Group {
            key: key("github.com:repo:acme/shop"),
            duration: secs(30),
            activities: vec![0, 1],
        }]
    );
}

#[test]
fn an_application_with_and_without_a_key_gives_an_entity_and_an_app_group() {
    let activities = [
        activity("editor", Some("editor:document:plan"), 0, 30),
        activity("editor", None, 100, 10),
    ];
    let groups = group(&activities);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].key, key("editor:document:plan"));
    assert_eq!(
        groups[1].key,
        GroupKey::App("com.example.editor".to_owned())
    );
}

#[test]
fn two_applications_without_keys_give_two_app_groups() {
    let activities = [
        activity("a", None, 0, 10),
        activity("b", None, 100, 20),
        activity("a", None, 200, 5),
    ];
    let groups = group(&activities);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].key, GroupKey::App("com.example.b".to_owned()));
    assert_eq!(groups[0].activities, [1]);
    assert_eq!(groups[1].key, GroupKey::App("com.example.a".to_owned()));
    assert_eq!(groups[1].activities, [0, 2]);
    assert_eq!(groups[1].duration, secs(15));
}

#[test]
fn equal_durations_are_ordered_by_the_key_text() {
    let activities = [
        activity("z", None, 0, 10),
        activity("a", Some("github.com:repo:b"), 100, 10),
        activity("a", Some("github.com:repo:a"), 200, 10),
        activity("b", None, 300, 10),
    ];
    let keys: Vec<String> = group(&activities)
        .iter()
        .map(|group| group.key.to_string())
        .collect();
    assert_eq!(
        keys,
        [
            "com.example.b",
            "com.example.z",
            "github.com:repo:a",
            "github.com:repo:b",
        ]
    );
}

#[test]
fn a_bundle_id_that_reads_like_a_key_stays_a_separate_group() {
    let activities = [
        activity("a", Some("x.y:k:id"), 0, 10),
        Activity {
            app: AppRef {
                bundle_id: "x.y:k:id".to_owned(),
                name: "odd".to_owned(),
            },
            ..activity("a", None, 100, 10)
        },
    ];
    let [entity, app] = activities;
    for input in [[entity.clone(), app.clone()], [app, entity]] {
        let groups = group(&input);
        assert_eq!(groups.len(), 2);
        assert!(matches!(groups[0].key, GroupKey::Entity(_)));
        assert!(matches!(groups[1].key, GroupKey::App(_)));
    }
}

#[test]
fn members_with_the_same_start_are_ordered_by_their_end() {
    let activities = [activity("a", None, 0, 20), activity("a", None, 0, 10)];
    assert_eq!(group(&activities)[0].activities, [1, 0]);
}

#[test]
fn the_indices_of_a_group_follow_the_start_not_the_input_order() {
    let activities = [
        activity("a", None, 200, 10),
        activity("a", None, 0, 10),
        activity("a", None, 100, 10),
    ];
    assert_eq!(group(&activities)[0].activities, [1, 2, 0]);
}

/// One generated activity: application, entity, start and length.
fn generated() -> impl Strategy<Value = Vec<Activity>> {
    prop::collection::vec(
        (0..3u8, prop::option::of(0..3u8), 0..100_000i64, 1..5_000i64),
        0..30,
    )
    .prop_map(|items| {
        items
            .into_iter()
            .map(|(app, entity, start, length)| {
                let entity = entity.map(|n| format!("github.com:repo:r{n}"));
                activity(&format!("app{app}"), entity.as_deref(), start, length)
            })
            .collect()
    })
}

/// Groups as (key text, duration, the activities as their identifying
/// start/length pairs), which do not depend on the input order.
type Described = Vec<(String, Duration, Vec<(UtcInstant, Duration)>)>;

fn describe(activities: &[Activity]) -> Described {
    group(activities)
        .iter()
        .map(|group| {
            let members = group
                .activities
                .iter()
                .map(|&i| {
                    (
                        activities[i].span.start().instant(),
                        activities[i].span.duration(),
                    )
                })
                .collect();
            (group.key.to_string(), group.duration, members)
        })
        .collect()
}

proptest! {
    #[test]
    fn every_activity_is_in_exactly_one_group_and_the_time_adds_up(
        activities in generated()
    ) {
        let groups = group(&activities);
        let mut seen = BTreeSet::new();
        let mut total = Duration::ZERO;
        for group in &groups {
            prop_assert!(!group.activities.is_empty());
            let mut sum = Duration::ZERO;
            for &index in &group.activities {
                prop_assert!(seen.insert(index));
                sum += activities[index].span.duration();
                let expected = activities[index].entity.clone().map_or_else(
                    || GroupKey::App(activities[index].app.bundle_id.clone()),
                    GroupKey::Entity,
                );
                prop_assert_eq!(&group.key, &expected);
            }
            prop_assert_eq!(group.duration, sum);
            total += sum;
        }
        prop_assert_eq!(seen.len(), activities.len());
        let all: Duration = activities.iter().map(|a| a.span.duration()).sum();
        prop_assert_eq!(total, all);
        for pair in groups.windows(2) {
            prop_assert!(pair[0].duration >= pair[1].duration);
        }
    }

    #[test]
    fn the_groups_do_not_depend_on_the_input_order(
        (activities, shuffled) in generated().prop_flat_map(|a| {
            let copy = a.clone();
            (Just(a), Just(copy).prop_shuffle())
        })
    ) {
        prop_assert_eq!(describe(&activities), describe(&shuffled));
    }
}
