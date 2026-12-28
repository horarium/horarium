//! End-to-end runs of the binary against a mock server, so CI needs no model.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use eval::dataset::Dataset;
use serde_json::{Value, json};

/// Serves `respond(request body)` as `(status, body)` until the test ends.
fn mock(
    respond: impl Fn(&Value) -> (u16, String) + Send + 'static,
) -> (String, Receiver<(String, Value)>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let endpoint = format!("http://{}", listener.local_addr().expect("local address"));
    let (seen, requests) = channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut reader = BufReader::new(stream.expect("accept"));
            let mut request_line = String::new();
            reader.read_line(&mut request_line).expect("request line");
            let mut length = 0;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).expect("header");
                if header.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().expect("content length");
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).expect("body");
            let body: Value = serde_json::from_slice(&body).expect("request is JSON");
            let (status, response) = respond(&body);
            // The test may have dropped the receiver; that is fine.
            let _ = seen.send((request_line, body));
            write!(
                reader.get_mut(),
                "HTTP/1.1 {status} Mock\r\nContent-Type: application/json\r\n\
                 Location: http://192.0.2.1/\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{response}",
                response.len()
            )
            .expect("respond");
        }
    });
    (endpoint, requests)
}

fn completion(content: &str) -> String {
    json!({ "choices": [{ "finish_reason": "stop", "message": { "content": content } }] })
        .to_string()
}

fn synthetic() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("synthetic/week1")
}

fn eval_binary(endpoint: &str, extra: &[&str]) -> Output {
    eval_binary_on(&synthetic(), endpoint, extra)
}

fn eval_binary_on(dataset: &Path, endpoint: &str, extra: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_eval"))
        .arg("--dataset")
        .arg(dataset)
        .args(["--endpoint", endpoint])
        .args(extra)
        // A proxy from the environment must not receive the data.
        .env("HTTP_PROXY", "http://192.0.2.1:9")
        .env("http_proxy", "http://192.0.2.1:9")
        .env("ALL_PROXY", "http://192.0.2.1:9")
        .output()
        .expect("run eval")
}

fn report(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).expect("stdout is the JSON report")
}

fn group_count(dataset: &Dataset) -> usize {
    dataset.days.iter().map(|d| d.groups.len()).sum()
}

/// Requests with examples and all requests of `--few-shot 2`, per dataset.
/// These pin the contents of `eval/synthetic/{week1,consultant,product-manager}`: an edit
/// there that adds, removes or relabels a group changes them, and this test
/// then fails on the count, not on the prompt logic.
const WEEK1: (usize, usize) = (109, 120);
const CONSULTANT: (usize, usize) = (80, 91);
const PRODUCT_MANAGER: (usize, usize) = (61, 76);

/// A mock that knows the gold labels and always answers with them.
fn oracle() -> impl Fn(&Value) -> (u16, String) {
    oracle_for(&synthetic())
}

/// The same oracle for any dataset directory.
fn oracle_for(dir: &Path) -> impl Fn(&Value) -> (u16, String) + use<> {
    let dataset = Dataset::load(dir).expect("synthetic dataset loads");
    move |request| {
        let user = request["messages"][1]["content"].as_str().expect("user");
        let user: Value = serde_json::from_str(user).expect("user message is JSON");
        let group = dataset
            .days
            .iter()
            .flat_map(|d| &d.groups)
            .find(|g| {
                user["entity"] == g.entity.as_str()
                    && user["activities"].as_array().is_some_and(|sent| {
                        sent.iter().all(|a| {
                            g.activities.iter().any(|b| {
                                a["title"] == b.title.as_str() && a["seconds"] == b.seconds
                            })
                        })
                    })
            })
            .expect("a known group");
        let content = json!({ "project": group.gold, "confidence": 0.9 }).to_string();
        (200, completion(&content))
    }
}

#[test]
fn reports_a_run_over_the_synthetic_dataset() {
    let (endpoint, requests) = mock(oracle());
    let output = eval_binary(&endpoint, &["--model", "mock"]);
    assert!(output.status.success(), "{output:?}");

    let dataset = Dataset::load(&synthetic()).expect("synthetic dataset loads");
    let report = report(&output);
    assert_eq!(report["dataset"], "synthetic-week1");
    assert_eq!(report["model"], "mock");
    assert_eq!(report["prompt_version"], eval::prompt::VERSION);
    assert_eq!(report["requests"], group_count(&dataset));
    assert_eq!(report["errors"]["count"], 0);
    assert_eq!(report["time_correct"]["share"], 1.0);
    assert_eq!(report["auto_assignments"]["precision"], 1.0);
    assert_eq!(
        report["latency"]["days"].as_array().map(Vec::len),
        Some(dataset.days.len())
    );

    let (request_line, body) = requests.recv().expect("a request");
    assert!(request_line.starts_with("POST /v1/chat/completions "));
    assert_eq!(body["response_format"]["type"], "json_schema");
}

#[test]
fn reports_a_run_over_the_consultant_dataset() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("synthetic/consultant");
    let (endpoint, _requests) = mock(oracle_for(&dir));
    let output = eval_binary_on(&dir, &endpoint, &["--model", "mock"]);
    assert!(output.status.success(), "{output:?}");

    let dataset = Dataset::load(&dir).expect("consultant dataset loads");
    let report = report(&output);
    assert_eq!(report["dataset"], "synthetic-consultant");
    assert_eq!(report["requests"], group_count(&dataset));
    assert_eq!(report["errors"]["count"], 0);
    assert_eq!(report["time_correct"]["share"], 1.0);
}

#[test]
fn reports_a_run_over_the_product_manager_dataset() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("synthetic/product-manager");
    let (endpoint, _requests) = mock(oracle_for(&dir));
    let output = eval_binary_on(&dir, &endpoint, &["--model", "mock"]);
    assert!(output.status.success(), "{output:?}");

    let dataset = Dataset::load(&dir).expect("product-manager dataset loads");
    let report = report(&output);
    assert_eq!(report["dataset"], "synthetic-product-manager");
    assert_eq!(report["requests"], group_count(&dataset));
    assert_eq!(report["errors"]["count"], 0);
    assert_eq!(report["time_correct"]["share"], 1.0);
}

/// The user message of every request, in the order sent.
fn user_messages(requests: &Receiver<(String, Value)>) -> Vec<Value> {
    requests
        .try_iter()
        .map(|(_, body)| {
            let user = body["messages"][1]["content"].as_str().expect("user");
            serde_json::from_str(user).expect("user message is JSON")
        })
        .collect()
}

/// Every title names its own day, so an example shows where it came from. The
/// same entities and projects recur on all days, the case most open to a leak.
#[test]
fn examples_never_come_from_the_scored_day_or_a_later_one() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("few-shot-leak");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("days")).expect("create the dataset");
    let manifest = json!({
        "format_version": 1,
        "name": "leak",
        "projects": [
            { "id": "a", "name": "A", "description": "A" },
            { "id": "b", "name": "B", "description": "B" }
        ]
    });
    std::fs::write(dir.join("dataset.json"), manifest.to_string()).expect("write");
    let dates = ["2026-03-02", "2026-03-03", "2026-03-04"];
    for date in dates {
        let group = |entity: &str, gold: &str| {
            json!({ "entity": entity, "gold": gold, "activities": [
                { "app": "Mail", "title": format!("{date} {entity}"), "seconds": 60 }
            ]})
        };
        let day = json!({ "date": date, "groups": [
            group("one", "a"), group("two", "b"), group("three", "a")
        ]});
        std::fs::write(dir.join(format!("days/{date}.json")), day.to_string()).expect("write");
    }

    let (endpoint, requests) = mock(|_| (200, completion(r#"{"project":"a","confidence":1}"#)));
    let output = eval_binary_on(&dir, &endpoint, &["--few-shot", "100"]);
    assert!(output.status.success(), "{output:?}");

    let sent = user_messages(&requests);
    assert_eq!(sent.len(), 9);
    for user in sent {
        let title = user["activities"][0]["title"].as_str().expect("title");
        let (scored, _) = title.split_once(' ').expect("date and entity");
        let examples = user["examples"].as_array().cloned().unwrap_or_default();
        // Three entities, each once per project, as soon as a day is behind.
        let expected = if scored == dates[0] { 0 } else { 3 };
        assert_eq!(examples.len(), expected, "{scored}");
        for example in examples {
            for activity in example["activities"].as_array().expect("activities") {
                let title = activity["title"].as_str().expect("title");
                let (date, _) = title.split_once(' ').expect("date and entity");
                assert!(date < scored, "{title} in a request of {scored}");
            }
        }
    }
}

/// The option on both shipped datasets: nothing to show on the first day, then
/// at most K examples per project.
#[test]
fn few_shot_adds_examples_on_the_synthetic_datasets() {
    for (name, with_examples) in [
        ("week1", WEEK1),
        ("consultant", CONSULTANT),
        ("product-manager", PRODUCT_MANAGER),
    ] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("synthetic")
            .join(name);
        let (endpoint, requests) = mock(oracle_for(&dir));
        let output = eval_binary_on(&dir, &endpoint, &["--few-shot", "2"]);
        assert!(output.status.success(), "{output:?}");

        let report = report(&output);
        assert_eq!(report["few_shot"], 2);
        assert_eq!(report["errors"]["count"], 0);
        let sent = user_messages(&requests);
        let decisions = report["decisions"].as_array().expect("decisions");
        assert_eq!(sent.len(), decisions.len());
        for (user, decision) in sent.iter().zip(decisions) {
            let examples = user["examples"].as_array().cloned().unwrap_or_default();
            assert_eq!(decision["examples"], examples.len());
            let mut per_project: HashMap<String, usize> = HashMap::new();
            for example in &examples {
                *per_project
                    .entry(example["project"].to_string())
                    .or_default() += 1;
            }
            assert!(per_project.values().all(|&n| n <= 2), "{per_project:?}");
        }
        let carried = sent.iter().filter(|u| u["examples"].is_array()).count();
        assert_eq!((carried, sent.len()), with_examples, "{name}");
    }

    let (endpoint, requests) = mock(oracle());
    let output = eval_binary(&endpoint, &[]);
    assert_eq!(report(&output)["few_shot"], 0);
    assert!(
        user_messages(&requests)
            .iter()
            .all(|u| u.get("examples").is_none())
    );
}

#[test]
fn invalid_answers_are_errors_and_not_none() {
    // "none" is a gold label in the dataset; an invalid answer must not match it.
    let (endpoint, _requests) = mock(|_| (200, completion("none")));
    let output = eval_binary(&endpoint, &[]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");

    let report = report(&output);
    assert_eq!(report["errors"]["count"], report["requests"]);
    assert_eq!(report["time_correct"]["correct_seconds"], 0);
    assert_eq!(report["auto_assignments"]["precision"], Value::Null);
    assert_eq!(report["decisions"][0]["project"], Value::Null);
    assert_eq!(report["decisions"][0]["error"]["kind"], "invalid_response");
}

#[test]
fn error_statuses_and_redirects_are_errors() {
    for status in [500, 307] {
        let (endpoint, _requests) = mock(move |_| (status, String::new()));
        let output = eval_binary(&endpoint, &[]);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let error = &report(&output)["decisions"][0]["error"];
        assert_eq!(error["kind"], "http_status");
        assert_eq!(error["detail"], status);
    }
}

#[test]
fn writes_the_report_to_a_file() {
    let (endpoint, _requests) = mock(oracle());
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("reports/out.json");
    let output = eval_binary(&endpoint, &["--out", out.to_str().expect("UTF-8 path")]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, [] as [u8; 0]);
    let written = std::fs::read(&out).expect("report file");
    let written: Value = serde_json::from_slice(&written).expect("JSON");
    assert_eq!(written["prompt_version"], eval::prompt::VERSION);
}

#[test]
fn fails_before_the_run_when_the_report_cannot_be_written() {
    let (endpoint, requests) = mock(oracle());
    // A directory cannot be opened as a file.
    let output = eval_binary(&endpoint, &["--out", env!("CARGO_TARGET_TMPDIR")]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(requests.try_recv().is_err(), "a request was sent");
}

#[test]
fn a_closed_standard_output_is_a_write_error() {
    let (closed, wait_until_closed) = channel::<()>();
    let answer = oracle();
    // The first answer is held back until nobody reads the report any more.
    let (endpoint, _requests) = mock(move |request| {
        // Returns at once after the sender is dropped.
        let _ = wait_until_closed.recv();
        answer(request)
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_eval"))
        .arg("--dataset")
        .arg(synthetic())
        .args(["--endpoint", &endpoint])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("run eval");
    drop(child.stdout.take());
    drop(closed);
    assert_eq!(child.wait().expect("eval exits").code(), Some(2));
}

#[test]
fn refuses_an_endpoint_that_is_not_a_local_server() {
    let remote = "must be on this machine";
    let shape = "must look like";
    let port = "invalid port";
    for (endpoint, reason) in [
        ("http://192.0.2.1:8080", remote),
        ("http://example.com", remote),
        ("http://127.0.0.1.example.com", remote),
        ("http://127.0.0.1@example.com", shape),
        ("https://127.0.0.1:8080", shape),
        ("http://127.0.0.1:80800", port),
        ("http://127.0.0.1:abc", port),
        ("http://127.0.0.1:", port),
        ("http://[::1]:80800", port),
    ] {
        let output = eval_binary(endpoint, &[]);
        assert_eq!(output.status.code(), Some(2), "{endpoint}: {output:?}");
        assert_eq!(output.stdout, [] as [u8; 0]);
        // An unreachable server also exits with 2, so pin why it was refused.
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(reason), "{endpoint}: {stderr}");
    }
}

#[test]
fn an_oversized_body_is_an_invalid_response() {
    let (endpoint, _requests) = mock(|_| (200, " ".repeat((1 << 20) + 1)));
    let output = eval_binary(&endpoint, &[]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let error = &report(&output)["decisions"][0]["error"];
    assert_eq!(error["kind"], "invalid_response");
    assert_eq!(error["detail"], "body is larger than 1 MiB");
}

/// A port that was free a moment ago: connections to it are refused.
fn dead_endpoint() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    format!("http://{}", listener.local_addr().expect("local address"))
}

#[test]
fn stops_when_the_server_does_not_respond() {
    let output = eval_binary(&dead_endpoint(), &[]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert_eq!(output.stdout, [] as [u8; 0]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("3 requests in a row"), "{stderr}");
}

#[test]
fn a_stopped_run_leaves_the_report_file_as_it_was() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("aborted");
    // Left over from an earlier test run, if any.
    let _ = std::fs::remove_dir_all(&dir);
    let new = dir.join("new.json");
    let earlier = dir.join("earlier.json");
    std::fs::create_dir_all(&dir).expect("create the directory");
    std::fs::write(&earlier, "an earlier report").expect("write");

    // Links to a missing file, absolute and relative: the links stay, no file
    // appears behind them.
    #[cfg(unix)]
    let (link, target) = (dir.join("link.json"), dir.join("target.json"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).expect("symlink");
    #[cfg(unix)]
    let (relative_link, relative_target) = (dir.join("relative.json"), dir.join("behind.json"));
    #[cfg(unix)]
    std::os::unix::fs::symlink("behind.json", &relative_link).expect("symlink");

    let outs = [
        &new,
        &earlier,
        #[cfg(unix)]
        &link,
        #[cfg(unix)]
        &relative_link,
    ];
    for out in outs {
        let out = out.to_str().expect("UTF-8 path");
        let output = eval_binary(&dead_endpoint(), &["--out", out]);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("3 requests in a row"), "{stderr}");
    }

    assert!(!new.exists(), "an empty report was left behind");
    #[cfg(unix)]
    {
        assert!(!target.exists(), "an empty report was left behind the link");
        assert!(link.is_symlink(), "the link was removed");
        assert!(
            !relative_target.exists(),
            "an empty report was left behind the link"
        );
        assert!(relative_link.is_symlink(), "the link was removed");
    }
    let kept = std::fs::read_to_string(&earlier).expect("the earlier report");
    assert_eq!(kept, "an earlier report");
}

/// A dataset of four days and four entities, written for `--history-rules`.
fn history_dataset(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("days")).expect("create the dataset");
    let manifest = json!({
        "format_version": 1,
        "name": name,
        "projects": [
            { "id": "a", "name": "A", "description": "A" },
            { "id": "b", "name": "B", "description": "B" }
        ]
    });
    std::fs::write(dir.join("dataset.json"), manifest.to_string()).expect("write");
    // `stable` is always a; `idle` is always none; `flip` disagrees with
    // itself on the second day; `fresh` appears from the third day on.
    let days = [
        (
            "2026-03-02",
            vec![("stable", "a"), ("idle", "none"), ("flip", "a")],
        ),
        (
            "2026-03-03",
            vec![("stable", "a"), ("idle", "none"), ("flip", "b")],
        ),
        (
            "2026-03-04",
            vec![
                ("stable", "a"),
                ("idle", "none"),
                ("flip", "a"),
                ("fresh", "a"),
            ],
        ),
        (
            "2026-03-05",
            vec![
                ("stable", "a"),
                ("idle", "none"),
                ("flip", "a"),
                ("fresh", "a"),
            ],
        ),
    ];
    for (date, groups) in days {
        let groups: Vec<Value> = groups
            .into_iter()
            .map(|(entity, gold)| {
                json!({ "entity": entity, "gold": gold, "activities": [
                    { "app": "Mail", "title": format!("{date} {entity}"), "seconds": 60 }
                ]})
            })
            .collect();
        let day = json!({ "date": date, "groups": groups });
        std::fs::write(dir.join(format!("days/{date}.json")), day.to_string()).expect("write");
    }
    dir
}

/// What the model was asked, as `"<date> <entity>"`.
fn asked(sent: &[Value]) -> Vec<String> {
    sent.iter()
        .map(|u| u["activities"][0]["title"].as_str().expect("title").into())
        .collect()
}

#[test]
fn the_history_step_takes_only_entities_that_earlier_days_agree_on() {
    let dir = history_dataset("history-rules");
    let (endpoint, requests) = mock(|_| (200, completion(r#"{"project":"a","confidence":0.9}"#)));
    let output = eval_binary_on(&dir, &endpoint, &["--history-rules", "2"]);
    assert!(output.status.success(), "{output:?}");

    // `stable` is taken from the third day on. `idle` is none every day, `flip`
    // disagrees with itself, `fresh` has one earlier day on the last day and
    // none, though a later day labels it, on the day it first appears.
    assert_eq!(
        asked(&user_messages(&requests)),
        [
            "2026-03-02 stable",
            "2026-03-02 idle",
            "2026-03-02 flip",
            "2026-03-03 stable",
            "2026-03-03 idle",
            "2026-03-03 flip",
            "2026-03-04 idle",
            "2026-03-04 flip",
            "2026-03-04 fresh",
            "2026-03-05 idle",
            "2026-03-05 flip",
            "2026-03-05 fresh",
        ]
    );
    let report = report(&output);
    assert_eq!(report["requests"], 14);
    let decisions = report["decisions"].as_array().expect("decisions");
    let from_history: Vec<(&str, &str)> = decisions
        .iter()
        .filter(|d| d["source"] == "history")
        .map(|d| (d["date"].as_str().unwrap(), d["entity"].as_str().unwrap()))
        .collect();
    assert_eq!(
        from_history,
        [("2026-03-04", "stable"), ("2026-03-05", "stable")]
    );
    assert!(decisions.iter().all(|d| d["source"] != Value::Null));
    assert_eq!(report["cascade"]["history"]["min_days"], 2);
    assert_eq!(report["cascade"]["history"]["count"], 2);
    assert_eq!(report["cascade"]["history"]["precision"], 1.0);
    assert_eq!(report["cascade"]["model"]["count"], 12);
    assert_eq!(
        report["cascade"]["time_correct"]["correct_seconds"],
        report["time_correct"]["correct_seconds"]
    );
}

#[test]
fn the_history_step_works_together_with_few_shot_examples() {
    let dir = history_dataset("history-rules-few-shot");
    let (endpoint, requests) = mock(|_| (200, completion(r#"{"project":"a","confidence":0.9}"#)));
    let output = eval_binary_on(
        &dir,
        &endpoint,
        &["--history-rules", "1", "--few-shot", "1"],
    );
    assert!(output.status.success(), "{output:?}");

    // From the second day `stable` is taken, so it is never asked again.
    let sent = user_messages(&requests);
    let asked = asked(&sent);
    assert!(asked.iter().any(|t| t == "2026-03-02 stable"));
    assert!(
        !asked
            .iter()
            .any(|t| t.ends_with(" stable") && !t.starts_with("2026-03-02"))
    );
    assert!(
        sent.iter()
            .any(|u| u["examples"].as_array().is_some_and(|a| !a.is_empty()))
    );
    assert_eq!(report(&output)["few_shot"], 1);
}

#[test]
fn without_the_option_every_group_is_asked_and_the_report_has_no_cascade() {
    let dir = history_dataset("history-rules-off");
    let (endpoint, requests) = mock(|_| (200, completion(r#"{"project":"a","confidence":0.9}"#)));
    let output = eval_binary_on(&dir, &endpoint, &[]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(asked(&user_messages(&requests)).len(), 14);
    let report = report(&output);
    assert!(report.get("cascade").is_none());
    assert!(report["decisions"][0].get("source").is_none());
}

#[test]
fn history_rules_refuses_zero_days() {
    let (endpoint, _requests) = mock(|_| (200, completion(r#"{"project":"a","confidence":1}"#)));
    let output = eval_binary(&endpoint, &["--history-rules", "0"]);
    assert_eq!(output.status.code(), Some(2));
}

/// `--few-shot-scope seen` sends the examples of `--few-shot` only for an
/// entity that an earlier day labeled; every other request is the same as in
/// the default scope.
#[test]
fn few_shot_scope_seen_sends_examples_only_for_seen_entities() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("synthetic")
        .join("week1");
    let run = |extra: &[&str]| {
        let (endpoint, requests) = mock(oracle_for(&dir));
        let output = eval_binary_on(&dir, &endpoint, extra);
        assert!(output.status.success(), "{output:?}");
        (report(&output), user_messages(&requests))
    };
    let (all, _) = run(&["--few-shot", "2"]);
    let (seen, sent) = run(&["--few-shot", "2", "--few-shot-scope", "seen"]);
    assert_eq!(all["few_shot_scope"], "all");
    assert_eq!(seen["few_shot_scope"], "seen");

    let all = all["decisions"].as_array().expect("decisions");
    let seen = seen["decisions"].as_array().expect("decisions");
    assert_eq!(all.len(), seen.len());
    let mut earlier: HashSet<String> = HashSet::new();
    let (mut kept, mut dropped) = (0, 0);
    let mut day = String::new();
    let mut today: Vec<String> = Vec::new();
    for ((a, s), user) in all.iter().zip(seen).zip(&sent) {
        let date = s["date"].as_str().expect("date").to_string();
        if date != day {
            earlier.extend(today.drain(..));
            day = date;
        }
        let entity = s["entity"].as_str().expect("entity").to_string();
        if earlier.contains(&entity) {
            assert_eq!(s["examples"], a["examples"], "{entity}");
            kept += usize::from(s["examples"].as_u64() > Some(0));
        } else {
            assert_eq!(s["examples"], 0, "{entity}");
            assert!(user.get("examples").is_none(), "{entity}");
            dropped += usize::from(a["examples"].as_u64() > Some(0));
        }
        today.push(entity);
    }
    assert!(kept > 0, "some seen entity got examples");
    assert!(dropped > 0, "some new entity lost its examples");
}
