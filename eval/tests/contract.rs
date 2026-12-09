//! The prompt version, the response schema, the metrics and the shipped dataset.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use eval::client::RequestError;
use eval::dataset::{Activity, Dataset, Group, Project};
use eval::prompt::{self, Answer, parse_answer};
use eval::report::{Decision, Report, Run};
use serde_json::{Value, json};

fn projects() -> Vec<Project> {
    vec![Project {
        id: "shop".into(),
        name: "Shop".into(),
        description: "An online shop".into(),
    }]
}

fn activity(title: &str, seconds: u64) -> Activity {
    Activity {
        app: "Safari".into(),
        title: title.into(),
        url: Some("https://github.com/acme/shop".into()),
        path: None,
        seconds,
    }
}

fn group(activities: Vec<Activity>) -> Group {
    Group {
        entity: "github.com:repo:acme/shop".into(),
        gold: "shop".into(),
        activities,
    }
}

/// Part of the versioned request that the golden file is too small to show.
#[test]
fn request_keeps_the_twenty_longest_activities() {
    let activities = (1..=25).map(|n| activity("t", n)).collect();
    let request = prompt::request("m", &projects(), &group(activities));
    let user = request["messages"][1]["content"].as_str().expect("user");
    let user: Value = serde_json::from_str(user).expect("user message is JSON");
    let sent: Vec<u64> = user["activities"]
        .as_array()
        .expect("activities")
        .iter()
        .filter_map(|a| a["seconds"].as_u64())
        .collect();
    assert_eq!(sent, (6..=25).rev().collect::<Vec<u64>>());
}

/// Fails when anything the model sees changes. Then bump `prompt::VERSION`, add
/// the new template next to the old one and record a new golden file.
#[test]
fn request_matches_the_golden_file_of_its_version() {
    let mut file = activity("short", 60);
    file.url = None;
    file.path = Some("/Users/sam/work/shop/cart.ts".into());
    let group = group(vec![file, activity("long \"quoted\"", 600)]);
    let golden: Value =
        serde_json::from_str(include_str!("golden/t1-v1.request.json")).expect("golden is JSON");
    assert_eq!(prompt::VERSION, "t1-v1");
    assert_eq!(prompt::request("m", &projects(), &group), golden);
}

#[test]
fn accepts_only_answers_that_satisfy_the_schema() {
    for (content, project) in [
        (r#"{"project":"shop","confidence":1}"#, "shop"),
        (r#" {"project":"none","confidence":0} "#, "none"),
        (r#"{"confidence":0.5,"project":"new"}"#, "new"),
    ] {
        let answer = parse_answer(content, &projects()).expect(content);
        assert_eq!(answer.project, project);
    }
    for content in [
        "",
        "none",
        "null",
        r#"["shop", 0.5]"#,
        r#"{"project":"shop"}"#,
        r#"{"confidence":0.5}"#,
        r#"{"project":"other","confidence":0.5}"#,
        r#"{"project":null,"confidence":0.5}"#,
        r#"{"project":"shop","confidence":"0.5"}"#,
        r#"{"project":"shop","confidence":1.5}"#,
        r#"{"project":"shop","confidence":-0.1}"#,
        r#"{"project":"shop","confidence":0.5,"why":"x"}"#,
        r#"{"project":"shop","project":"none","confidence":0.5}"#,
        r#"{"project":"shop","confidence":0.5} trailing"#,
        "```json\n{\"project\":\"shop\",\"confidence\":0.5}\n```",
    ] {
        assert!(parse_answer(content, &projects()).is_err(), "{content}");
    }
}

#[test]
fn metrics_are_weighted_by_time() {
    let decision = |date, seconds, gold, project: Option<&str>, confidence, latency| {
        let outcome = project.map_or_else(
            || Err(RequestError::InvalidResponse("bad")),
            |p| {
                Ok(Answer {
                    project: p.into(),
                    confidence,
                })
            },
        );
        Decision::new(date, "e", seconds, gold, outcome, latency)
    };
    let run = Run {
        dataset: "d",
        endpoint: "http://127.0.0.1:1",
        model: "m",
        prompt_version: prompt::VERSION,
        threshold: 0.8,
    };
    let report = Report::new(
        &run,
        vec![
            // Auto-assigned and right; exactly at the threshold.
            decision("2026-03-02", 300, "a", Some("a"), 0.8, 10),
            // Auto-assigned and wrong.
            decision("2026-03-02", 100, "a", Some("b"), 0.9, 20),
            // Right, but below the threshold.
            decision("2026-03-02", 200, "b", Some("b"), 0.5, 30),
            // "none" is a correct decision but assigns nothing.
            decision("2026-03-03", 250, "none", Some("none"), 1.0, 40),
            // An error on a "none" group is not correct.
            decision("2026-03-03", 150, "none", None, 0.0, 100),
        ],
    );
    assert_eq!(report.time_correct.total_seconds, 1000);
    assert_eq!(report.time_correct.correct_seconds, 750);
    assert!((report.time_correct.share - 0.75).abs() < 1e-9);
    assert_eq!(report.auto_assignments.count, 2);
    assert_eq!(report.auto_assignments.precision, Some(0.75));
    assert_eq!(report.errors.count, 1);
    assert_eq!(report.errors.seconds, 150);
    assert_eq!(report.latency.days.len(), 2);
    assert_eq!(report.latency.mean_day_ms, 100);
    assert_eq!(report.latency.max_day_ms, 140);
    let json = json!(report);
    assert_eq!(json["prompt_version"], "t1-v1");
}

#[test]
fn synthetic_dataset_is_large_and_varied_enough() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("synthetic/week1");
    let dataset = Dataset::load(&dir).expect("synthetic dataset loads");
    assert!(dataset.projects.len() >= 8);
    // Two simulated weeks of five working days.
    assert!(dataset.days.len() >= 10);
    assert_eq!(dataset.days[0].date, "2026-03-02");
    assert_eq!(dataset.days[dataset.days.len() - 1].date, "2026-03-13");

    let groups: Vec<&Group> = dataset.days.iter().flat_map(|d| &d.groups).collect();
    let apps: HashSet<&str> = groups
        .iter()
        .flat_map(|g| &g.activities)
        .map(|a| a.app.as_str())
        .collect();
    // Development, design, meetings and email.
    for app in ["Visual Studio Code", "Figma", "Zoom", "Mail"] {
        assert!(apps.contains(app), "no {app} activity");
    }
    for project in &dataset.projects {
        assert!(
            groups.iter().any(|g| g.gold == project.id),
            "no time for {}",
            project.id
        );
    }
    assert!(groups.iter().any(|g| g.gold == "none"));
    assert!(groups.iter().any(|g| g.gold == "new"));
}

#[test]
fn consultant_dataset_has_overlapping_clients_and_hard_cases() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("synthetic/consultant");
    let dataset = Dataset::load(&dir).expect("consultant dataset loads");
    assert!(dataset.projects.len() >= 8);
    assert!(dataset.days.len() >= 10);
    // Two calendar weeks.
    assert_eq!(dataset.days[0].date, "2026-03-02");
    assert_eq!(dataset.days[dataset.days.len() - 1].date, "2026-03-13");

    let groups: Vec<&Group> = dataset.days.iter().flat_map(|d| &d.groups).collect();
    for project in &dataset.projects {
        assert!(
            groups.iter().any(|g| g.gold == project.id),
            "no time for {}",
            project.id
        );
    }
    assert!(groups.iter().any(|g| g.gold == "none"));
    assert!(groups.iter().any(|g| g.gold == "new"));

    // Ambiguous entities: one entity key that is labeled with different
    // projects on different days. Their README share must hold.
    let mut golds: HashMap<&str, HashSet<&str>> = HashMap::new();
    for group in &groups {
        golds.entry(&group.entity).or_default().insert(&group.gold);
    }
    let ambiguous: HashSet<&str> = golds
        .iter()
        .filter(|(_, g)| g.len() > 1)
        .map(|(e, _)| *e)
        .collect();
    // The dataset README lists these six entities with their seconds and the
    // total. Change the README and this table together.
    let documented: [(&str, u64); 6] = [
        ("us.zoom.xos:meeting:weekly-sync", 7_737),
        ("com.microsoft.Excel:document:hours-tracker", 6_031),
        (
            "docs.google.com:spreadsheet:industry-benchmarks-2026",
            6_653,
        ),
        (
            "com.microsoft.Powerpoint:document:workshop-master-deck",
            8_408,
        ),
        ("com.apple.mail:thread:procurement-intro", 1_331),
        ("com.microsoft.Word:document:pricing-survey-results", 8_298),
    ];
    let mut shared: BTreeMap<&str, u64> = BTreeMap::new();
    for group in groups
        .iter()
        .filter(|g| ambiguous.contains(g.entity.as_str()))
    {
        *shared.entry(group.entity.as_str()).or_default() += group.seconds();
    }
    assert_eq!(shared, BTreeMap::from(documented), "shared entities");
    let total: u64 = groups.iter().map(|g| g.seconds()).sum();
    let hard: u64 = shared.values().sum();
    assert_eq!((hard, total), (38_458, 119_159), "README share");
    assert!(hard * 10 >= total, "ambiguous time is {hard} of {total}");

    // The mock oracle finds a group by entity, title and seconds, so an
    // ambiguous activity must be unique on those.
    let mut seen = HashSet::new();
    for group in groups
        .iter()
        .filter(|g| ambiguous.contains(g.entity.as_str()))
    {
        for activity in &group.activities {
            assert!(
                seen.insert((&group.entity, &activity.title, activity.seconds)),
                "{} {} is not unique",
                group.entity,
                activity.title
            );
        }
    }
}
