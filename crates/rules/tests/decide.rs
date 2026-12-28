//! Rule-table and property tests of `RuleSet::decide` (ADR-0023).

use std::collections::BTreeMap;
use std::path::PathBuf;

use horarium_activities::Activity;
use horarium_collector_api::{AppRef, Url};
use horarium_model::{ProjectId, Span, Timestamp, UtcInstant, Zone};
use horarium_rules::{
    Approver, Condition, Origin, Rule, RuleDecision, RuleId, RuleSet, RuleSetError, RuleState,
};
use proptest::prelude::*;

fn activity(title: Option<&str>, url: Option<&str>, document: Option<&str>) -> Activity {
    let zone = Zone::iana("UTC").expect("a zone");
    let start = Timestamp::new(UtcInstant::from_second(1_000).expect("instant"), zone);
    Activity {
        span: Span::new(start, UtcInstant::from_second(2_000).expect("instant")).expect("span"),
        app: AppRef {
            bundle_id: "com.example.editor".to_owned(),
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

fn rule(id: &str, project: u64, condition: Condition) -> Rule {
    Rule {
        id: RuleId::new(id),
        project: ProjectId::new(project),
        condition,
        origin: Origin::Manual,
        approved_by: Approver::User,
        state: RuleState::Enabled,
    }
}

fn all(members: Vec<Condition>) -> Condition {
    Condition::all(members).expect("all")
}

fn any_of(members: Vec<Condition>) -> Condition {
    Condition::any(members).expect("any")
}

fn not(inner: Condition) -> Condition {
    Condition::not(inner).expect("not")
}

fn set(rules: Vec<Rule>) -> RuleSet {
    RuleSet::new(rules).expect("unique ids")
}

fn winner(decision: &RuleDecision<'_>) -> (String, u64) {
    match decision {
        RuleDecision::Winner(explanation) => {
            (explanation.rule.id.to_string(), explanation.project().get())
        }
        other => panic!("expected a winner, got {other:?}"),
    }
}

fn conflict(decision: &RuleDecision<'_>) -> Vec<String> {
    match decision {
        RuleDecision::Conflict(rules) => rules.iter().map(|rule| rule.id.to_string()).collect(),
        other => panic!("expected a conflict, got {other:?}"),
    }
}

#[test]
fn no_match_without_a_matching_rule() {
    let rules = set(vec![rule("r1", 1, Condition::title_contains("alpha"))]);
    assert!(matches!(
        rules.decide(&activity(Some("beta"), None, None)),
        RuleDecision::NoMatch
    ));
    assert!(matches!(
        set(vec![]).decide(&activity(None, None, None)),
        RuleDecision::NoMatch
    ));
}

#[test]
fn a_single_match_wins_and_explains_itself() {
    let mut only = rule("r_0142", 7, Condition::title_contains("alpha"));
    only.origin = Origin::Confirmation;
    only.approved_by = Approver::Agent("claude".to_owned());
    let rules = set(vec![only]);
    let decision = rules.decide(&activity(Some("alpha"), None, None));
    let RuleDecision::Winner(explanation) = decision else {
        panic!("expected a winner");
    };
    assert_eq!(explanation.rule.id.as_str(), "r_0142");
    assert_eq!(explanation.rule.origin, Origin::Confirmation);
    assert_eq!(explanation.rule.approved_by.to_string(), "agent:claude");
    assert_eq!(explanation.project(), ProjectId::new(7));
    assert!(explanation.also.is_empty());
}

#[test]
fn a_more_specific_rule_wins_over_a_broader_one() {
    let broad = rule("r1", 1, Condition::url_host("example.com"));
    let narrow = rule(
        "r2",
        2,
        all(vec![
            Condition::url_host("example.com"),
            Condition::url_path_starts_with("/acme/"),
        ]),
    );
    let rules = set(vec![broad, narrow]);
    let hit = activity(None, Some("https://example.com/acme/x"), None);
    assert_eq!(winner(&rules.decide(&hit)), ("r2".to_owned(), 2));
    let other = activity(None, Some("https://example.com/other"), None);
    assert_eq!(winner(&rules.decide(&other)), ("r1".to_owned(), 1));
}

#[test]
fn counters_are_compared_left_to_right() {
    // Location outranks any number of title leaves.
    let location = rule("r1", 1, Condition::url_host("example.com"));
    let titles = rule(
        "r2",
        2,
        all(vec![
            Condition::title_contains("a"),
            Condition::title_contains("b"),
            Condition::title_contains("c"),
        ]),
    );
    let rules = set(vec![titles, location]);
    let hit = activity(Some("abc"), Some("https://example.com/"), None);
    assert_eq!(winner(&rules.decide(&hit)), ("r1".to_owned(), 1));

    // Title outranks application.
    let title = rule("r3", 3, Condition::title_contains("a"));
    let app = rule(
        "r4",
        4,
        all(vec![
            Condition::bundle_id("com.example.editor"),
            Condition::app_name("Editor"),
        ]),
    );
    let rules = set(vec![app, title]);
    assert_eq!(
        winner(&rules.decide(&activity(Some("a"), None, None))),
        ("r3".to_owned(), 3)
    );
}

#[test]
fn every_leaf_has_the_class_of_the_adr() {
    let entity = [1, 0, 0, 0, 0];
    let location = [0, 1, 0, 0, 0];
    let title = [0, 0, 1, 0, 0];
    let application = [0, 0, 0, 1, 0];
    let pattern = |built: Result<Condition, _>| built.expect("a pattern");
    let rows = [
        (
            Condition::entity_key("example.com:repo:acme/shop").expect("a key"),
            entity,
        ),
        (Condition::url_host("example.com"), location),
        (
            Condition::url_host_suffix("example.com").expect("a suffix"),
            location,
        ),
        (Condition::site_host("example.com"), location),
        (Condition::url_path_starts_with("/a"), location),
        (pattern(Condition::url_path_pattern("a")), location),
        (Condition::document_starts_with("/w/"), location),
        (pattern(Condition::document_pattern("a")), location),
        (Condition::title_equals("a"), title),
        (Condition::title_contains("a"), title),
        (Condition::title_starts_with("a"), title),
        (pattern(Condition::title_pattern("a")), title),
        (Condition::field_equals("page", "a"), title),
        (Condition::field_contains("page", "a"), title),
        (Condition::field_starts_with("page", "a"), title),
        (pattern(Condition::field_pattern("page", "a")), title),
        (Condition::bundle_id("com.example.editor"), application),
        (Condition::app_name("Editor"), application),
        (Condition::app_profile("editor"), application),
        (Condition::app_family("jetbrains"), application),
        (Condition::entity_kind("repo"), application),
    ];
    for (condition, counters) in rows {
        assert_eq!(
            condition.specificity().counters(),
            counters,
            "{condition:?}"
        );
    }
}

#[test]
fn a_catalog_field_does_not_outrank_a_url_host() {
    let host = rule("r1", 1, Condition::url_host("news.example"));
    let page = rule(
        "r2",
        2,
        all(vec![
            Condition::app_family("chromium"),
            Condition::field_contains("page", "Acme"),
        ]),
    );
    let rules = set(vec![page, host]);
    let mut hit = activity(None, Some("https://news.example/a"), None);
    hit.app_family = Some("chromium".to_owned());
    hit.fields
        .insert("page".to_owned(), "Acme wins award".to_owned());
    assert_eq!(winner(&rules.decide(&hit)), ("r1".to_owned(), 1));
}

#[test]
fn any_is_as_specific_as_its_weakest_branch() {
    let either = rule(
        "r1",
        1,
        any_of(vec![
            Condition::url_host("example.com"),
            Condition::title_contains("a"),
        ]),
    );
    let title = rule("r2", 2, Condition::title_contains("a"));
    let rules = set(vec![either.clone(), title]);
    // Same rank although the activity matches `any` through its host.
    let hit = activity(Some("a"), Some("https://example.com/"), None);
    assert_eq!(conflict(&rules.decide(&hit)), vec!["r1", "r2"]);
    assert_eq!(either.condition.specificity().counters(), [0, 0, 1, 0, 0]);
}

#[test]
fn not_counts_as_a_negation_whatever_it_holds() {
    assert_eq!(
        not(Condition::url_host("example.com"))
            .specificity()
            .counters(),
        [0, 0, 0, 0, 1]
    );
    let plain = rule("r1", 1, Condition::bundle_id("com.example.editor"));
    let narrowed = rule(
        "r2",
        2,
        all(vec![
            Condition::bundle_id("com.example.editor"),
            not(Condition::title_contains("private")),
        ]),
    );
    let rules = set(vec![plain, narrowed]);
    assert_eq!(
        winner(&rules.decide(&activity(Some("work"), None, None))),
        ("r2".to_owned(), 2)
    );
    assert_eq!(
        winner(&rules.decide(&activity(Some("private"), None, None))),
        ("r1".to_owned(), 1)
    );
    // A negation never outranks a positive leaf of an earlier counter.
    let negated = rule("r3", 3, not(Condition::title_contains("x")));
    let located = rule("r4", 4, Condition::document_starts_with("/w/"));
    let rules = set(vec![negated, located]);
    assert_eq!(
        winner(&rules.decide(&activity(Some("y"), None, Some("/w/a")))),
        ("r4".to_owned(), 4)
    );
}

#[test]
fn an_exception_outranks_every_rule_it_tied_with() {
    let broad = rule(
        "r1",
        1,
        all(vec![
            Condition::document_starts_with("/w/"),
            not(Condition::document_starts_with("/w/acme/")),
        ]),
    );
    let beta = rule("r2", 2, Condition::document_starts_with("/w/beta/"));
    let rules = set(vec![broad, beta]);
    let hit = activity(None, None, Some("/w/beta/a"));
    assert_eq!(winner(&rules.decide(&hit)), ("r1".to_owned(), 1));
}

#[test]
fn equal_rank_with_different_projects_is_a_conflict() {
    let rules = set(vec![
        rule("r2", 2, Condition::title_contains("a")),
        rule("r1", 1, Condition::title_contains("b")),
        rule("r3", 3, Condition::bundle_id("com.example.editor")),
    ]);
    // The lower-ranked r3 is not part of the conflict.
    let decision = rules.decide(&activity(Some("ab"), None, None));
    assert_eq!(conflict(&decision), vec!["r1", "r2"]);
}

#[test]
fn equal_rank_with_one_project_is_not_a_conflict() {
    let mut second = rule("r1", 5, Condition::title_contains("b"));
    second.origin = Origin::Agent;
    let rules = set(vec![rule("r2", 5, Condition::title_contains("a")), second]);
    let decision = rules.decide(&activity(Some("ab"), None, None));
    let RuleDecision::Winner(explanation) = decision else {
        panic!("expected a winner");
    };
    assert_eq!(explanation.rule.id.as_str(), "r1");
    assert_eq!(explanation.also.len(), 1);
    assert_eq!(explanation.also[0].id.as_str(), "r2");
}

#[test]
fn a_disabled_rule_never_wins_and_never_conflicts() {
    let mut disabled = rule(
        "r1",
        1,
        all(vec![
            Condition::url_host("example.com"),
            Condition::title_contains("a"),
        ]),
    );
    disabled.state = RuleState::Disabled;
    let rules = set(vec![
        disabled.clone(),
        rule("r2", 2, Condition::bundle_id("com.example.editor")),
    ]);
    let hit = activity(Some("a"), Some("https://example.com/"), None);
    assert_eq!(winner(&rules.decide(&hit)), ("r2".to_owned(), 2));

    let only = set(vec![disabled]);
    assert!(matches!(only.decide(&hit), RuleDecision::NoMatch));

    let tied = {
        let mut other = rule("r3", 3, Condition::title_contains("a"));
        other.state = RuleState::Disabled;
        set(vec![other, rule("r4", 4, Condition::title_contains("a"))])
    };
    assert_eq!(winner(&tied.decide(&hit)), ("r4".to_owned(), 4));
}

#[test]
fn duplicate_ids_are_rejected() {
    let error = RuleSet::new(vec![
        rule("r1", 1, Condition::title_contains("a")),
        rule("r1", 2, Condition::title_contains("b")),
    ])
    .expect_err("duplicate");
    assert_eq!(error, RuleSetError::DuplicateId(RuleId::new("r1")));
}

fn rule_for(index: usize, project: u64, shape: u8) -> Rule {
    let condition = match shape % 6 {
        0 => Condition::title_contains("a"),
        1 => Condition::bundle_id("com.example.editor"),
        2 => Condition::url_host("example.com"),
        3 => all(vec![
            Condition::url_host("example.com"),
            Condition::title_contains("a"),
        ]),
        4 => any_of(vec![
            Condition::title_contains("a"),
            Condition::document_starts_with("/w/"),
        ]),
        _ => all(vec![
            Condition::bundle_id("com.example.editor"),
            not(Condition::title_contains("b")),
        ]),
    };
    let mut rule = rule(&format!("r{index:02}"), project, condition);
    if shape.is_multiple_of(7) {
        rule.state = RuleState::Disabled;
    }
    rule
}

fn summary(decision: &RuleDecision<'_>) -> String {
    match decision {
        RuleDecision::NoMatch => "none".to_owned(),
        RuleDecision::Conflict(rules) => format!(
            "conflict {:?}",
            rules
                .iter()
                .map(|rule| rule.id.to_string())
                .collect::<Vec<_>>()
        ),
        RuleDecision::Winner(explanation) => format!(
            "winner {} {} {:?} {:?}",
            explanation.rule.id,
            explanation.project(),
            explanation
                .also
                .iter()
                .map(|rule| rule.id.to_string())
                .collect::<Vec<_>>(),
            explanation.specificity
        ),
    }
}

proptest! {
    #[test]
    fn decide_does_not_depend_on_the_order_of_rules(
        specs in proptest::collection::vec((1u64..4, any::<u8>()), 0..10),
        keys in proptest::collection::vec(any::<u32>(), 10),
        title in proptest::option::of("[ab]{0,3}"),
        host in proptest::bool::ANY,
        document in proptest::bool::ANY,
    ) {
        let rules: Vec<Rule> = specs
            .iter()
            .enumerate()
            .map(|(index, (project, shape))| rule_for(index, *project, *shape))
            .collect();
        let url = host.then_some("https://example.com/x");
        let doc = document.then_some("/w/file");
        let subject = activity(title.as_deref(), url, doc);

        let mut tagged: Vec<(u32, Rule)> = keys.iter().copied().zip(rules.iter().cloned()).collect();
        tagged.sort_by_key(|(key, _)| *key);
        let shuffled: Vec<Rule> = tagged.into_iter().map(|(_, rule)| rule).collect();

        let mut reversed = rules.clone();
        reversed.reverse();

        let expected = summary(&set(rules).decide(&subject));
        prop_assert_eq!(&expected, &summary(&set(reversed).decide(&subject)));
        prop_assert_eq!(&expected, &summary(&set(shuffled).decide(&subject)));
    }
}
