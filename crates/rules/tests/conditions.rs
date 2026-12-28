//! Rule-table, construction and property tests of conditions.

use std::collections::BTreeMap;
use std::path::PathBuf;

use horarium_activities::Activity;
use horarium_collector_api::{AppRef, Url};
use horarium_model::{EntityKey, EntityKeyError, Span, Timestamp, UtcInstant, Zone};
use horarium_rules::{Condition, ConditionError, MAX_DEPTH, MAX_INPUT_BYTES, MAX_LEAVES};
use proptest::prelude::*;

fn activity(title: Option<&str>, url: Option<&str>, document: Option<&str>) -> Activity {
    let zone = Zone::iana("UTC").expect("a zone");
    let start = Timestamp::new(UtcInstant::from_second(1_000).expect("instant"), zone);
    Activity {
        span: Span::new(start, UtcInstant::from_second(2_000).expect("instant")).expect("span"),
        app: AppRef {
            bundle_id: "com.Example.Editor".to_owned(),
            name: "Editor".to_owned(),
        },
        title: title.map(str::to_owned),
        document: document.map(PathBuf::from),
        url: url.map(|text| Url::parse(text).expect("a url")),
        fields: BTreeMap::new(),
        entity: None,
        app_profile: None,
        app_family: None,
        site_host: None,
    }
}

fn with_profile(mut activity: Activity, profile: &str, family: Option<&str>) -> Activity {
    activity.app_profile = Some(profile.to_owned());
    activity.app_family = family.map(str::to_owned);
    activity
}

fn with_site(mut activity: Activity, host: &str) -> Activity {
    activity.site_host = Some(host.to_owned());
    activity
}

fn with_entity(mut activity: Activity, source: &str, kind: &str, id: &str) -> Activity {
    activity.entity = Some(EntityKey::new(source, kind, id).expect("a key"));
    activity
}

fn with_field(mut activity: Activity, name: &str, value: &str) -> Activity {
    activity.fields.insert(name.to_owned(), value.to_owned());
    activity
}

fn ok(result: Result<Condition, ConditionError>) -> Condition {
    result.expect("a valid condition")
}

/// One row per leaf operation: the condition, an activity it matches, one it
/// does not, and one without the value (`None` for the app leaves, which every
/// activity has).
struct Row {
    name: &'static str,
    condition: Condition,
    hit: Activity,
    miss: Activity,
    without: Option<Activity>,
}

// A table: one row per leaf operation.
#[allow(clippy::too_many_lines)]
fn rows() -> Vec<Row> {
    let bare = activity(None, None, None);
    vec![
        Row {
            name: "bundle_id",
            condition: Condition::bundle_id("COM.example.editor"),
            hit: bare.clone(),
            miss: Activity {
                app: AppRef {
                    bundle_id: "com.example.other".to_owned(),
                    name: "Editor".to_owned(),
                },
                ..bare.clone()
            },
            without: None,
        },
        Row {
            name: "app_name",
            condition: Condition::app_name("Editor"),
            hit: bare.clone(),
            miss: Activity {
                app: AppRef {
                    bundle_id: "com.Example.Editor".to_owned(),
                    name: "editor".to_owned(),
                },
                ..bare.clone()
            },
            without: None,
        },
        Row {
            name: "title_equals",
            condition: Condition::title_equals("Inbox"),
            hit: activity(Some("Inbox"), None, None),
            miss: activity(Some("inbox"), None, None),
            without: Some(bare.clone()),
        },
        Row {
            name: "title_contains",
            condition: Condition::title_contains("plan"),
            hit: activity(Some("Q3 plan v2"), None, None),
            miss: activity(Some("Q3 Plan v2"), None, None),
            without: Some(bare.clone()),
        },
        Row {
            name: "title_starts_with",
            condition: Condition::title_starts_with("Q3"),
            hit: activity(Some("Q3 plan"), None, None),
            miss: activity(Some("the Q3 plan"), None, None),
            without: Some(bare.clone()),
        },
        Row {
            name: "title_pattern",
            condition: ok(Condition::title_pattern(r"^#\d+ ")),
            hit: activity(Some("#42 fix"), None, None),
            miss: activity(Some("fix #42"), None, None),
            without: Some(bare.clone()),
        },
        Row {
            name: "title_pattern with (?i)",
            condition: ok(Condition::title_pattern(r"(?i)^inbox$")),
            hit: activity(Some("INBOX"), None, None),
            miss: activity(Some("INBOX 2"), None, None),
            without: Some(bare.clone()),
        },
        Row {
            name: "url_host",
            condition: Condition::url_host("Example.com"),
            hit: activity(None, Some("https://example.com/a"), None),
            miss: activity(None, Some("https://www.example.com/a"), None),
            without: Some(bare.clone()),
        },
        Row {
            name: "url_host_suffix",
            condition: ok(Condition::url_host_suffix("Example.com")),
            hit: activity(None, Some("https://docs.example.com/a"), None),
            miss: activity(None, Some("https://notexample.com/a"), None),
            without: Some(bare.clone()),
        },
        Row {
            name: "url_host_suffix does not match the bare domain",
            condition: ok(Condition::url_host_suffix(".example.com")),
            hit: activity(None, Some("https://a.b.example.com/"), None),
            miss: activity(None, Some("https://example.com/"), None),
            without: Some(bare.clone()),
        },
        Row {
            name: "url_path_starts_with",
            condition: Condition::url_path_starts_with("/issues/"),
            hit: activity(None, Some("https://example.com/issues/7?x=1"), None),
            miss: activity(None, Some("https://example.com/pulls/7"), None),
            without: Some(bare.clone()),
        },
        Row {
            name: "url_path_pattern",
            condition: ok(Condition::url_path_pattern(r"^/[a-z]+/\d+$")),
            hit: activity(None, Some("https://example.com/issues/7"), None),
            miss: activity(None, Some("https://example.com/issues/seven"), None),
            without: Some(bare.clone()),
        },
        Row {
            name: "document_starts_with",
            condition: Condition::document_starts_with("/work/"),
            hit: activity(None, None, Some("/work/plan.md")),
            miss: activity(None, None, Some("/home/plan.md")),
            without: Some(bare.clone()),
        },
        Row {
            name: "document_pattern",
            condition: ok(Condition::document_pattern(r"\.md$")),
            hit: activity(None, None, Some("/work/plan.md")),
            miss: activity(None, None, Some("/work/plan.txt")),
            without: Some(bare.clone()),
        },
        Row {
            name: "app_profile",
            condition: Condition::app_profile("pycharm"),
            hit: with_profile(bare.clone(), "pycharm", Some("jetbrains")),
            miss: with_profile(bare.clone(), "idea", Some("jetbrains")),
            without: Some(bare.clone()),
        },
        Row {
            name: "app_family",
            condition: Condition::app_family("jetbrains"),
            hit: with_profile(bare.clone(), "pycharm", Some("jetbrains")),
            miss: with_profile(bare.clone(), "cursor", Some("vscode")),
            without: Some(with_profile(bare.clone(), "slack", None)),
        },
        Row {
            name: "site_host",
            condition: Condition::site_host("docs.example.com"),
            hit: with_site(bare.clone(), "docs.example.com"),
            miss: with_site(bare.clone(), "github.com"),
            without: Some(bare.clone()),
        },
        Row {
            name: "entity_key",
            condition: ok(Condition::entity_key("github.com:repo:acme/shop")),
            hit: with_entity(bare.clone(), "github.com", "repo", "acme/shop"),
            miss: with_entity(bare.clone(), "github.com", "repo", "acme/other"),
            without: Some(bare.clone()),
        },
        Row {
            name: "entity_kind",
            condition: Condition::entity_kind("repo"),
            hit: with_entity(bare.clone(), "github.com", "repo", "acme/shop"),
            miss: with_entity(bare.clone(), "github.com", "issue", "acme/shop"),
            without: Some(bare.clone()),
        },
        Row {
            name: "field_equals",
            condition: Condition::field_equals("workspace", "~/work/acme"),
            hit: with_field(bare.clone(), "workspace", "~/work/acme"),
            miss: with_field(bare.clone(), "workspace", "~/work/other"),
            without: Some(bare.clone()),
        },
        Row {
            name: "field_contains",
            condition: Condition::field_contains("workspace", "acme"),
            hit: with_field(bare.clone(), "workspace", "~/work/acme/shop"),
            miss: with_field(bare.clone(), "workspace", "~/work/Acme/shop"),
            without: Some(bare.clone()),
        },
        Row {
            name: "field_starts_with",
            condition: Condition::field_starts_with("workspace", "~/work/acme/"),
            hit: with_field(bare.clone(), "workspace", "~/work/acme/shop"),
            miss: with_field(bare.clone(), "workspace", "~/work/other/shop"),
            without: Some(bare.clone()),
        },
        Row {
            name: "field_pattern",
            condition: ok(Condition::field_pattern("workspace", r"^~/work/acme/")),
            hit: with_field(bare.clone(), "workspace", "~/work/acme/shop"),
            miss: with_field(bare.clone(), "workspace", "~/tmp/acme/shop"),
            without: Some(bare),
        },
    ]
}

#[test]
fn every_leaf_matches_misses_and_is_false_without_its_value() {
    for row in rows() {
        assert!(row.condition.matches(&row.hit), "{}: hit", row.name);
        assert!(!row.condition.matches(&row.miss), "{}: miss", row.name);
        if let Some(without) = &row.without {
            assert!(!row.condition.matches(without), "{}: without", row.name);
            let negated = ok(Condition::not(row.condition.clone()));
            assert!(negated.matches(without), "{}: not without", row.name);
        }
    }
}

#[test]
fn an_entity_key_leaf_matches_after_the_same_normalization() {
    let activity = with_entity(
        activity(None, None, None),
        "GitHub.COM",
        "Repo",
        "  acme/shop\t",
    );
    let leaf = ok(Condition::entity_key("GITHUB.com:REPO:acme/shop"));
    assert!(leaf.matches(&activity));
    let spaced = ok(Condition::entity_key("github.com:repo:  acme/shop  "));
    assert!(spaced.matches(&activity));
}

#[test]
fn an_invalid_entity_key_is_an_error() {
    assert_eq!(
        Condition::entity_key("not-a-key").unwrap_err(),
        ConditionError::InvalidEntityKey(EntityKeyError::MissingPart)
    );
}

#[test]
fn an_entity_kind_leaf_ignores_ascii_case() {
    let activity = with_entity(
        activity(None, None, None),
        "github.com",
        "Repo",
        "acme/shop",
    );
    assert!(Condition::entity_kind("REPO").matches(&activity));
    assert!(Condition::entity_kind("repo").matches(&activity));
}

#[test]
fn a_site_host_leaf_ignores_ascii_case() {
    let activity = with_site(activity(None, None, None), "docs.example.com");
    assert!(Condition::site_host("Docs.Example.COM").matches(&activity));
}

#[test]
fn a_url_without_a_host_has_no_host() {
    let a = activity(None, Some("mailto:someone@example.com"), None);
    assert!(!Condition::url_host("example.com").matches(&a));
    assert!(!ok(Condition::url_host_suffix("example.com")).matches(&a));
}

#[test]
fn a_trailing_dot_does_not_change_the_host() {
    let dotted = activity(None, Some("https://docs.example.com./a"), None);
    let plain = activity(None, Some("https://docs.example.com/a"), None);
    for a in [&dotted, &plain] {
        for host in ["docs.example.com", "docs.example.com."] {
            assert!(Condition::url_host(host).matches(a));
        }
        for suffix in ["example.com", ".example.com."] {
            assert!(ok(Condition::url_host_suffix(suffix)).matches(a));
        }
    }
}

#[test]
fn a_prefix_is_a_text_prefix_not_a_path_component() {
    let workshop = activity(None, None, Some("/workshop/plan.md"));
    assert!(Condition::document_starts_with("/work").matches(&workshop));
    assert!(!Condition::document_starts_with("/work/").matches(&workshop));
    let archive = activity(None, Some("https://example.com/issues-archive/7"), None);
    assert!(Condition::url_path_starts_with("/issues").matches(&archive));
    assert!(!Condition::url_path_starts_with("/issues/").matches(&archive));
}

#[test]
fn combinators_follow_their_truth_tables() {
    let a = activity(Some("Inbox"), None, None);
    let yes = || Condition::title_equals("Inbox");
    let no = || Condition::title_equals("Other");
    assert!(ok(Condition::all(vec![yes(), yes()])).matches(&a));
    assert!(!ok(Condition::all(vec![yes(), no()])).matches(&a));
    assert!(ok(Condition::any(vec![no(), yes()])).matches(&a));
    assert!(!ok(Condition::any(vec![no(), no()])).matches(&a));
    assert!(ok(Condition::not(no())).matches(&a));
    assert!(!ok(Condition::not(yes())).matches(&a));
}

#[test]
fn a_title_over_the_input_limit_never_matches_a_pattern() {
    let long = "a".repeat(MAX_INPUT_BYTES + 1);
    let at_limit = "a".repeat(MAX_INPUT_BYTES);
    let pattern = ok(Condition::title_pattern("a"));
    assert!(pattern.matches(&activity(Some(&at_limit), None, None)));
    assert!(!pattern.matches(&activity(Some(&long), None, None)));
    let negated = ok(Condition::not(pattern));
    assert!(negated.matches(&activity(Some(&long), None, None)));
    // The limit is for patterns; a plain comparison still sees the title.
    assert!(Condition::title_contains("a").matches(&activity(Some(&long), None, None)));
}

#[test]
fn an_invalid_pattern_is_an_error() {
    for result in [
        Condition::title_pattern("("),
        Condition::url_path_pattern("[a-"),
        Condition::document_pattern("*"),
        Condition::field_pattern("workspace", "("),
    ] {
        assert!(matches!(result, Err(ConditionError::InvalidPattern(_))));
    }
}

#[test]
fn a_pattern_over_the_size_limit_is_an_error() {
    let huge = r"\pL{100}".repeat(2_000);
    assert!(matches!(
        Condition::title_pattern(&huge),
        Err(ConditionError::InvalidPattern(_))
    ));
}

#[test]
fn an_empty_combinator_is_an_error() {
    assert_eq!(
        Condition::all(vec![]).unwrap_err(),
        ConditionError::EmptyCombinator
    );
    assert_eq!(
        Condition::any(vec![]).unwrap_err(),
        ConditionError::EmptyCombinator
    );
}

#[test]
fn an_empty_host_suffix_is_an_error() {
    for suffix in ["", ".", "..", "..example.com", "example..com"] {
        assert_eq!(
            Condition::url_host_suffix(suffix).unwrap_err(),
            ConditionError::EmptyHostSuffix
        );
    }
}

fn nested(levels: usize) -> Result<Condition, ConditionError> {
    let mut condition = Condition::title_equals("x");
    for level in 0..levels {
        condition = if level % 2 == 0 {
            Condition::not(condition)?
        } else {
            Condition::all(vec![condition])?
        };
    }
    Ok(condition)
}

#[test]
fn nesting_is_limited() {
    assert!(nested(MAX_DEPTH).is_ok());
    assert_eq!(nested(MAX_DEPTH + 1).unwrap_err(), ConditionError::TooDeep);
}

#[test]
fn the_deepest_condition_evaluates() {
    let condition = nested(MAX_DEPTH).expect("at the limit");
    // Eight `not` levels cancel out.
    assert!(condition.matches(&activity(Some("x"), None, None)));
}

#[test]
fn the_number_of_leaves_is_limited() {
    let leaves = |count: usize| (0..count).map(|_| Condition::title_equals("x")).collect();
    assert!(Condition::any(leaves(MAX_LEAVES)).is_ok());
    assert_eq!(
        Condition::any(leaves(MAX_LEAVES + 1)).unwrap_err(),
        ConditionError::TooManyLeaves
    );
    // The leaves of nested members add up.
    let half = ok(Condition::all(leaves(MAX_LEAVES / 2 + 1)));
    assert_eq!(
        Condition::any(vec![half.clone(), half]).unwrap_err(),
        ConditionError::TooManyLeaves
    );
}

/// A random leaf, drawn from fixed texts so that it matches often.
fn leaf() -> impl Strategy<Value = Condition> {
    prop_oneof![
        Just(Condition::title_equals("a")),
        Just(Condition::title_contains("b")),
        Just(Condition::title_starts_with("c")),
        Just(ok(Condition::title_pattern("^[ab]+$"))),
        Just(Condition::url_host("example.com")),
        Just(ok(Condition::url_host_suffix("example.com"))),
        Just(Condition::url_path_starts_with("/a")),
        Just(Condition::document_starts_with("/w")),
        Just(Condition::bundle_id("com.example.editor")),
    ]
}

fn any_activity() -> impl Strategy<Value = Activity> {
    (
        proptest::option::of("[abc]{0,4}"),
        proptest::option::of(prop_oneof![
            Just("https://example.com/a"),
            Just("https://x.example.com/b"),
            Just("https://other.org/a"),
        ]),
        proptest::option::of(prop_oneof![Just("/w/a.md"), Just("/h/a.md")]),
    )
        .prop_map(|(title, url, document)| activity(title.as_deref(), url, document))
}

proptest! {
    #[test]
    fn double_negation_is_the_identity(c in leaf(), a in any_activity()) {
        let twice = ok(Condition::not(ok(Condition::not(c.clone()))));
        prop_assert_eq!(twice.matches(&a), c.matches(&a));
    }

    #[test]
    fn de_morgan_holds(
        members in proptest::collection::vec(leaf(), 1..6),
        a in any_activity(),
    ) {
        let negated = |members: &[Condition]| -> Vec<Condition> {
            members.iter().cloned().map(|m| ok(Condition::not(m))).collect()
        };
        let not_all = ok(Condition::not(ok(Condition::all(members.clone()))));
        let any_not = ok(Condition::any(negated(&members)));
        prop_assert_eq!(not_all.matches(&a), any_not.matches(&a));

        let not_any = ok(Condition::not(ok(Condition::any(members.clone()))));
        let all_not = ok(Condition::all(negated(&members)));
        prop_assert_eq!(not_any.matches(&a), all_not.matches(&a));
    }
}
