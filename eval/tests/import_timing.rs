//! Runs the importer on a small synthetic Timing-shaped export and loads the
//! result with the harness's own loader.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use eval::dataset::Dataset;
use serde_json::Value;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/timing-export.json"
);

fn out_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("import-timing-{name}"));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn import(input: &str, out: &Path, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_import-timing"))
        .args(["--input", input, "--out"])
        .arg(out)
        .args(extra)
        .output()
        .expect("run import-timing")
}

fn group<'a>(dataset: &'a Dataset, date: &str, entity: &str) -> &'a eval::dataset::Group {
    dataset
        .days
        .iter()
        .find(|d| d.date == date)
        .and_then(|d| d.groups.iter().find(|g| g.entity == entity))
        .unwrap_or_else(|| panic!("no group {entity} on {date}"))
}

#[test]
fn labeled_time_becomes_a_dataset_the_runner_accepts() {
    let out = out_dir("skip");
    let output = import(FIXTURE, &out, &["--utc-offset", "+01:00"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let dataset = Dataset::load(&out).expect("dataset loads");
    // Ids follow labeled time: Beta Site has 65 minutes, Acme Shop 36.
    let projects: Vec<(&str, &str)> = dataset
        .projects
        .iter()
        .map(|p| (p.id.as_str(), p.name.as_str()))
        .collect();
    assert_eq!(projects, [("p1", "Beta Site"), ("p2", "Acme Shop")]);

    let dates: Vec<&str> = dataset.days.iter().map(|d| d.date.as_str()).collect();
    assert_eq!(dates, ["2026-03-02", "2026-03-03"]);

    // Two pages of one repository, with a minority label and the unlabeled
    // page left out.
    let github = group(&dataset, "2026-03-02", "Safari:url:github.com/acme/shop");
    assert_eq!(github.gold, "p2");
    assert_eq!(github.seconds(), 35 * 60);
    assert_eq!(github.activities.len(), 3);

    let word = group(
        &dataset,
        "2026-03-02",
        "Microsoft Word:dir:/Users/demo/Clients/Beta",
    );
    assert_eq!((word.gold.as_str(), word.seconds()), ("p1", 40 * 60));

    // Counters and bidi marks differ, the entity does not.
    let mail = group(&dataset, "2026-03-02", "Mail:title:inbox");
    assert_eq!((mail.seconds(), mail.activities.len()), (6 * 60, 2));

    // 23:50 local time for 20 minutes: split at midnight.
    let terminal = "Terminal:dir:/Users/demo/code/beta";
    assert_eq!(group(&dataset, "2026-03-02", terminal).seconds(), 600);
    assert_eq!(group(&dataset, "2026-03-03", terminal).seconds(), 600);

    // No unlabeled time and no zero-length record.
    assert!(
        dataset
            .days
            .iter()
            .flat_map(|d| &d.groups)
            .all(|g| g.gold != "none")
    );

    let summary: Value = serde_json::from_str(
        &fs::read_to_string(out.join("import-summary.json")).expect("summary"),
    )
    .expect("summary is JSON");
    assert_eq!(summary["groups"], 5);
    assert_eq!(summary["seconds"], 101 * 60);
    assert_eq!(summary["unlabeled"], "skip");
    let ceiling = summary["purity_ceiling"].as_f64().expect("ceiling");
    assert!((ceiling - 96.0 / 101.0).abs() < 1e-9, "{ceiling}");
    let pure = &summary["purity_buckets"][0];
    assert_eq!(
        (pure["groups"].as_u64(), pure["seconds"].as_u64()),
        (Some(4), Some(66 * 60))
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("2 days, 5 groups, 2 projects"), "{stderr}");
}

#[test]
fn unlabeled_time_can_be_kept_as_none() {
    let out = out_dir("none");
    let output = import(
        FIXTURE,
        &out,
        &["--unlabeled", "none", "--utc-offset", "+01:00"],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let dataset = Dataset::load(&out).expect("dataset loads");
    assert_eq!(group(&dataset, "2026-03-02", "Calendar:app").gold, "none");
    let github = group(&dataset, "2026-03-02", "Safari:url:github.com/acme/shop");
    assert_eq!((github.gold.as_str(), github.seconds()), ("p2", 40 * 60));
}

#[test]
fn utc_is_the_default_day_boundary() {
    let out = out_dir("utc");
    let output = import(FIXTURE, &out, &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let dataset = Dataset::load(&out).expect("dataset loads");
    assert_eq!(dataset.days.len(), 1);
}

#[test]
fn a_non_empty_output_directory_is_refused() {
    let out = out_dir("busy");
    fs::create_dir_all(&out).expect("create");
    fs::write(out.join("old.json"), "{}").expect("write");
    let output = import(FIXTURE, &out, &[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("is not empty"));
}

/// Runs the importer with a file size limit of zero, so that its first write
/// fails after the output directories exist.
#[cfg(unix)]
fn import_that_cannot_write(out: &Path) -> Output {
    Command::new("sh")
        // The ignored signal is inherited: the write fails instead of the
        // process being killed.
        .args(["-c", "trap '' XFSZ; ulimit -f 0; exec \"$@\"", "sh"])
        .arg(env!("CARGO_BIN_EXE_import-timing"))
        .args(["--input", FIXTURE, "--out"])
        .arg(out)
        .output()
        .expect("run import-timing")
}

#[cfg(unix)]
#[test]
fn a_failed_run_does_not_block_a_retry() {
    let root = out_dir("retry");
    fs::create_dir_all(&root).expect("create");

    // A directory that the run creates, with its parent, is removed.
    let new = root.join("parent/out");
    // An empty directory that was already there stays, empty.
    let existing = root.join("existing");
    fs::create_dir(&existing).expect("create");

    for out in [&new, &existing] {
        let output = import_that_cannot_write(out);
        assert_eq!(output.status.code(), Some(2));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("cannot write"), "{stderr}");
        assert!(!stderr.contains("cannot remove"), "{stderr}");
    }
    assert!(!root.join("parent").exists());
    assert_eq!(fs::read_dir(&existing).expect("still there").count(), 0);

    for out in [&new, &existing] {
        let output = import(FIXTURE, out, &[]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Dataset::load(out).expect("dataset loads");
    }
}

#[test]
fn a_bad_record_is_named_by_position_without_its_text() {
    let dir = out_dir("bad");
    fs::create_dir_all(&dir).expect("create");
    let input = dir.join("export.json");
    fs::write(
        &input,
        r#"[{"activityTitle":"Secret plan","application":"Notes","project":"X",
            "startDate":"yesterday","duration":"0:01:00"}]"#,
    )
    .expect("write");
    let output = import(input.to_str().expect("utf-8 path"), &dir.join("out"), &[]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("record 0: startDate"), "{stderr}");
    assert!(!stderr.contains("Secret"), "{stderr}");
}

#[test]
fn an_export_without_projects_has_nothing_to_score() {
    let dir = out_dir("empty");
    fs::create_dir_all(&dir).expect("create");
    let input = dir.join("export.json");
    fs::write(
        &input,
        r#"[{"application":"Notes","startDate":"2026-03-02T09:00:00Z","duration":"0:01:00"}]"#,
    )
    .expect("write");
    let output = import(input.to_str().expect("utf-8 path"), &dir.join("out"), &[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("no record has a Timing project"));
}
