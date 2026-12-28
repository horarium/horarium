//! The prompt version, the response schema, the metrics and the shipped dataset.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use eval::client::RequestError;
use eval::dataset::{Activity, Dataset, Day, Group, Project};
use eval::prompt::{self, Answer, parse_answer};
use eval::report::{Decision, Report, Run, Source};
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
    let request = prompt::request("m", &projects(), &[], &group(activities));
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

/// Fails when anything the model sees changes. Then bump `prompt::VERSION`, name
/// the templates after it and record new golden files. Git history keeps the old
/// ones.
#[test]
fn request_matches_the_golden_file_of_its_version() {
    let mut file = activity("short", 60);
    file.url = None;
    file.path = Some("/Users/sam/work/shop/cart.ts".into());
    let group = group(vec![file, activity("long \"quoted\"", 600)]);
    let golden: Value =
        serde_json::from_str(include_str!("golden/t1-v2.request.json")).expect("golden is JSON");
    assert_eq!(prompt::VERSION, "t1-v2");
    assert_eq!(prompt::request("m", &projects(), &[], &group), golden);
}

/// The same guard for a request that carries examples. It also pins how many
/// activities of an example are sent.
#[test]
fn request_with_examples_matches_the_golden_file_of_its_version() {
    let mut earlier = group((1..=4).map(|n| activity("earlier", n * 10)).collect());
    earlier.entity = "mail:thread:dana".into();
    let scored = group(vec![activity("today", 60)]);
    let golden: Value = serde_json::from_str(include_str!("golden/t1-v2.few-shot.request.json"))
        .expect("golden is JSON");
    assert_eq!(prompt::VERSION, "t1-v2");
    assert_eq!(
        prompt::request("m", &projects(), &[&earlier], &scored),
        golden
    );
}

#[test]
fn examples_prefer_the_scored_entity_then_recent_days() {
    let labeled = |entity: &str, gold: &str, seconds| Group {
        entity: entity.into(),
        gold: gold.into(),
        activities: vec![activity(entity, seconds)],
    };
    let day = |date: &str, groups| Day {
        date: date.into(),
        groups,
    };
    let earlier = [
        day(
            "2026-03-02",
            vec![
                labeled("chat:dana", "shop", 10),
                labeled("old", "shop", 900),
                labeled("repeated", "shop", 20),
            ],
        ),
        day(
            "2026-03-03",
            vec![
                labeled("short", "shop", 30),
                labeled("repeated", "shop", 40),
                labeled("news", "none", 999),
                labeled("prospect", "new", 999),
            ],
        ),
    ];
    let chosen = |per_project| -> Vec<(&str, u64)> {
        prompt::examples(&projects(), &earlier, "chat:dana", per_project)
            .iter()
            .map(|g| (g.entity.as_str(), g.seconds()))
            .collect()
    };
    assert_eq!(chosen(0), []);
    assert_eq!(chosen(2), [("chat:dana", 10), ("repeated", 40)]);
    // Each entity once, and nothing labeled "none" or "new".
    assert_eq!(
        chosen(10),
        [
            ("chat:dana", 10),
            ("repeated", 40),
            ("short", 30),
            ("old", 900)
        ]
    );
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
        few_shot: 0,
        few_shot_scope: eval::FewShotScope::All,
        history_min_days: None,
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
    assert_eq!(json["prompt_version"], "t1-v2");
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

#[test]
fn product_manager_dataset_has_ambiguous_shared_entities() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("synthetic/product-manager");
    let dataset = Dataset::load(&dir).expect("product-manager dataset loads");
    assert!(dataset.projects.len() >= 6);
    let dates: Vec<&str> = dataset.days.iter().map(|d| d.date.as_str()).collect();
    assert_eq!(
        dates,
        [
            "2026-03-02",
            "2026-03-03",
            "2026-03-04",
            "2026-03-05",
            "2026-03-06"
        ]
    );
    for day in &dataset.days {
        let seconds: u64 = day.groups.iter().map(Group::seconds).sum();
        assert!(seconds >= 6 * 3_600, "{} has {seconds} seconds", day.date);
    }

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

    let mut golds: HashMap<&str, HashSet<&str>> = HashMap::new();
    for group in &groups {
        golds.entry(&group.entity).or_default().insert(&group.gold);
    }
    let ambiguous: HashSet<&str> = golds
        .iter()
        .filter(|(_, g)| g.len() > 1)
        .map(|(e, _)| *e)
        .collect();
    // The dataset README lists these five entities with their seconds and the
    // total. Change the README and this table together.
    let documented: [(&str, u64); 5] = [
        ("us.zoom.xos:meeting:weekly-product-review", 10_047),
        ("com.tinyspeck.slackmacgap:channel:product", 11_050),
        ("docs.google.com:spreadsheet:roadmap-2026", 8_370),
        ("lumora-labs.atlassian.net:issue:PROD-50", 8_670),
        (
            "lumora-labs.atlassian.net:page:product-meeting-notes",
            5_235,
        ),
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
    assert_eq!((hard, total), (43_372, 130_852), "README share");
    assert!(hard * 5 >= total, "ambiguous time is {hard} of {total}");

    // Only the rest of the day may tell the projects apart, never the title.
    let mut titles: HashMap<&str, HashSet<&str>> = HashMap::new();
    for group in groups
        .iter()
        .filter(|g| ambiguous.contains(g.entity.as_str()))
    {
        let in_group = group.activities.iter().map(|a| a.title.as_str());
        titles.entry(&group.entity).or_default().extend(in_group);
    }
    for (entity, titles) in &titles {
        assert_eq!(titles.len(), 1, "{entity} titles differ: {titles:?}");
    }

    // Shared groups whose project no unshared entity of the same day has: the
    // README says how many there are.
    let mut unsupported = (0, 0);
    for day in &dataset.days {
        let shown: HashSet<&str> = day
            .groups
            .iter()
            .filter(|g| !ambiguous.contains(g.entity.as_str()))
            .map(|g| g.gold.as_str())
            .collect();
        for group in &day.groups {
            if ambiguous.contains(group.entity.as_str()) && !shown.contains(group.gold.as_str()) {
                unsupported = (unsupported.0 + 1, unsupported.1 + group.seconds());
            }
        }
    }
    assert_eq!(unsupported, (5, 10_190), "README unsupported groups");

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

/// The figures quoted in `eval/README.md`: requests, all seconds, then for
/// `min_days` 1, 2 and 3 the history step's requests, seconds and correct
/// seconds.
#[test]
fn history_step_coverage_of_the_synthetic_datasets_is_pinned() {
    type Figures = (&'static str, (usize, u64), [(usize, u64, u64); 3]);
    let expected: [Figures; 3] = [
        (
            "week1",
            (120, 131_630),
            [
                (67, 82_342, 82_342),
                (38, 46_376, 46_376),
                (16, 19_830, 19_830),
            ],
        ),
        (
            "consultant",
            (91, 119_159),
            [(24, 33_582, 25_267), (5, 4_196, 4_196), (1, 607, 607)],
        ),
        (
            "product-manager",
            (76, 130_852),
            [(14, 26_705, 15_620), (2, 4_070, 1_980), (0, 0, 0)],
        ),
    ];
    for (name, (requests, seconds), steps) in expected {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("synthetic")
            .join(name);
        let dataset = Dataset::load(&dir).expect("dataset loads");
        for (min_days, (count, taken, correct)) in (1..).zip(steps) {
            let got = eval::history::coverage(&dataset, min_days).expect("days in order");
            let want = eval::history::Coverage {
                requests,
                history_requests: count,
                seconds,
                history_seconds: taken,
                history_correct_seconds: correct,
            };
            assert_eq!(got, want, "{name} min_days {min_days}");
        }
    }
}

/// `cascade.time_correct` is the history step's correct time plus the model's,
/// and equals `time_correct` of the whole report.
#[test]
fn cascade_time_correct_is_the_sum_of_both_steps() {
    let model = |seconds, gold: &str, answer: &str| {
        let outcome = Ok(Answer {
            project: answer.into(),
            confidence: 0.9,
        });
        let mut decision = Decision::new("2026-03-03", "m", seconds, gold, outcome, 5);
        decision.source = Some(Source::Model);
        decision
    };
    let history = |seconds, gold: &str, project: &str| {
        Decision::from_history("2026-03-03", "h", seconds, gold, project)
    };
    let run = Run {
        dataset: "d",
        endpoint: "http://127.0.0.1:1",
        model: "m",
        prompt_version: prompt::VERSION,
        few_shot: 0,
        few_shot_scope: eval::FewShotScope::All,
        history_min_days: Some(2),
        threshold: 0.8,
    };
    let report = Report::new(
        &run,
        vec![
            history(400, "a", "a"),
            history(100, "b", "a"),
            model(300, "b", "b"),
            model(200, "a", "none"),
        ],
    );
    let cascade = report.cascade.as_ref().expect("a cascade");
    assert_eq!((cascade.history.count, cascade.history.seconds), (2, 500));
    assert_eq!(cascade.history.correct_seconds, 400);
    assert_eq!(cascade.history.precision, Some(0.8));
    assert_eq!(cascade.history.coverage, Some(0.5));
    assert_eq!((cascade.model.count, cascade.model.seconds), (2, 500));
    assert_eq!(cascade.model.correct_seconds, 300);
    assert_eq!(cascade.model.share, Some(0.5));
    assert_eq!(cascade.model.time_correct_share, Some(0.3));
    assert_eq!(cascade.time_correct.total_seconds, 1000);
    assert_eq!(
        cascade.time_correct.correct_seconds,
        cascade.history.correct_seconds + cascade.model.correct_seconds
    );
    assert_eq!(cascade.time_correct.correct_seconds, 700);
    assert_eq!(
        cascade.time_correct.correct_seconds,
        report.time_correct.correct_seconds
    );
    assert!((cascade.time_correct.share - report.time_correct.share).abs() < 1e-12);
    // A history decision is a confident assignment without a request.
    assert_eq!(json!(report)["decisions"][0]["source"], "history");
    assert_eq!(json!(report)["decisions"][0]["latency_ms"], 0);
}

/// Without `--history-rules` the report has no trace of the cascade.
#[test]
fn a_report_without_the_option_has_no_cascade_fields() {
    let run = Run {
        dataset: "d",
        endpoint: "http://127.0.0.1:1",
        model: "m",
        prompt_version: prompt::VERSION,
        few_shot: 0,
        few_shot_scope: eval::FewShotScope::All,
        history_min_days: None,
        threshold: 0.8,
    };
    let outcome = Ok(Answer {
        project: "a".into(),
        confidence: 0.9,
    });
    let report = Report::new(
        &run,
        vec![Decision::new("2026-03-02", "e", 60, "a", outcome, 1)],
    );
    let json = json!(report);
    assert!(json.get("cascade").is_none());
    assert!(json["decisions"][0].get("source").is_none());
}

fn sweep_report(answers: &[(u64, &str, &str, f64)]) -> Value {
    let run = Run {
        dataset: "d",
        endpoint: "http://127.0.0.1:1",
        model: "m",
        prompt_version: prompt::VERSION,
        few_shot: 0,
        few_shot_scope: eval::FewShotScope::All,
        history_min_days: None,
        threshold: 0.8,
    };
    let decisions = answers
        .iter()
        .map(|&(seconds, gold, project, confidence)| {
            let outcome = Ok(Answer {
                project: project.into(),
                confidence,
            });
            Decision::new("2026-03-02", "e", seconds, gold, outcome, 1)
        })
        .collect();
    json!(Report::new(&run, decisions))["threshold_sweep"].clone()
}

fn point(sweep: &Value, threshold: f64) -> &Value {
    sweep["points"]
        .as_array()
        .expect("points")
        .iter()
        .find(|p| (p["threshold"].as_f64().expect("threshold") - threshold).abs() < 1e-9)
        .expect("threshold in the sweep")
}

/// Precision and coverage per threshold, and the lowest one that reaches 95%.
#[test]
fn the_sweep_finds_the_lowest_threshold_with_95_percent_precision() {
    // Wrong answers are the unsure ones; time totals 1000 s.
    let sweep = sweep_report(&[
        (400, "a", "a", 0.9),
        (300, "a", "a", 0.8),
        (200, "a", "b", 0.6),
        (100, "none", "a", 0.4),
    ]);
    assert_eq!(sweep["eligible"], true);
    assert_eq!(sweep["target_precision"], 0.95);
    assert_eq!(sweep["points"].as_array().expect("points").len(), 21);
    // At 0.4 everything is assigned: 700 of 1000 s right.
    let low = point(&sweep, 0.4);
    assert_eq!(low["seconds"], 1000);
    assert_eq!(low["precision"], 0.7);
    // At 0.65 only the two confident answers remain.
    let mid = point(&sweep, 0.65);
    assert_eq!(mid["count"], 2);
    assert_eq!(mid["coverage"], 0.7);
    assert_eq!(mid["precision"], 1.0);
    // Above every confidence nothing is assigned.
    let high = point(&sweep, 1.0);
    assert_eq!(high["count"], 0);
    assert!(high["precision"].is_null());
    assert!(high["coverage"].as_f64().is_some_and(|c| c == 0.0));
    assert_eq!(sweep["threshold_for_target"], 0.65);
}

#[test]
fn no_threshold_is_recommended_when_none_reaches_95_percent() {
    let sweep = sweep_report(&[(100, "a", "a", 0.9), (100, "a", "b", 0.95)]);
    assert_eq!(sweep["eligible"], true);
    assert!(sweep["threshold_for_target"].is_null());
}

/// A constant confidence cannot rank answers: the model is not eligible, even
/// though its answers happen to be right.
#[test]
fn a_constant_confidence_is_not_eligible_for_auto_assignment() {
    let sweep = sweep_report(&[(100, "a", "a", 0.95), (100, "b", "b", 0.95)]);
    assert_eq!(sweep["eligible"], false);
    assert!(sweep["threshold_for_target"].is_null());
    // The points are still reported.
    assert_eq!(point(&sweep, 0.95)["precision"], 1.0);
}

/// The history step always answers 1; it must not make a constant model look
/// eligible.
#[test]
fn history_decisions_do_not_count_towards_eligibility() {
    let run = Run {
        dataset: "d",
        endpoint: "http://127.0.0.1:1",
        model: "m",
        prompt_version: prompt::VERSION,
        few_shot: 0,
        few_shot_scope: eval::FewShotScope::All,
        history_min_days: Some(1),
        threshold: 0.8,
    };
    let model = Ok(Answer {
        project: "a".into(),
        confidence: 0.95,
    });
    let mut asked = Decision::new("2026-03-02", "e", 60, "a", model, 1);
    asked.source = Some(Source::Model);
    let report = Report::new(
        &run,
        vec![
            Decision::from_history("2026-03-02", "h", 60, "a", "a"),
            asked,
        ],
    );
    assert_eq!(json!(report)["threshold_sweep"]["eligible"], false);
}
