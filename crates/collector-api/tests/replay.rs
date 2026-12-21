//! The replay format and the snapshot test of the fixtures.
//!
//! To update the expected span lists after an intended change, run
//! `UPDATE_FIXTURES=1 cargo test -p horarium-collector-api --test replay`
//! and review the diff.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use horarium_collector_api::{
    Catalog, Coalescer, Collector, Exclusions, Input, Moment, MonotonicInstant, Pause, Permission,
    PermissionReport, PrivacyFilter, RawSpan, ReplayCollector, ReplayError,
};
use horarium_model::{Timestamp, Zone};

/// Every recording, with the pause the test issues while replaying it.
const FIXTURES: [(&str, Option<ScriptedPause>); 7] = [
    ("office-day", None),
    ("travel-day", None),
    ("interrupted-day", None),
    ("excluded-app", None),
    ("safari-opted-in", None),
    ("lock-and-sleep", None),
    // Paused for 5 minutes at 08:00:45, between the third and fourth lines
    // of input.
    (
        "paused",
        Some(ScriptedPause {
            before_input: 3,
            at: "2027-03-01T08:00:45Z",
            zone: "Europe/Madrid",
            mono: Duration::from_secs(45),
            length: Duration::from_mins(5),
        }),
    ),
];

/// A pause the test issues during a replay. A pause is a command, not an
/// observation, so recordings hold none.
struct ScriptedPause {
    /// Index of the input the pause comes before.
    before_input: usize,
    at: &'static str,
    zone: &'static str,
    mono: Duration,
    length: Duration,
}

impl ScriptedPause {
    fn issue(&self, pause: &mut Pause) -> Input {
        let now = Moment {
            at: Timestamp::new(
                self.at.parse().expect("a time"),
                Zone::iana(self.zone).expect("a zone"),
            ),
            mono: MonotonicInstant::new(self.mono),
            idle_for: Duration::ZERO,
        };
        let deadline = now.mono.checked_add(self.length).expect("no overflow");
        pause.pause_until(now, deadline)
    }
}

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/replay")
}

fn replay(name: &str, scripted: Option<&ScriptedPause>) -> Vec<RawSpan> {
    let mut collector = ReplayCollector::open(fixtures().join(format!("{name}.jsonl")))
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    let (sender, receiver) = mpsc::channel();
    collector
        .subscribe(Box::new(move |input| {
            sender.send(input).expect("receiver is alive");
        }))
        .expect("replay starts");

    let filter = PrivacyFilter::new(Catalog::default(), Exclusions::built_in());
    let mut coalescer = Coalescer::default();
    let mut pause = Pause::default();
    let mut spans: Vec<RawSpan> = Vec::new();
    for (index, input) in receiver.into_iter().enumerate() {
        if let Some(scripted) = scripted.filter(|s| s.before_input == index) {
            spans.extend(coalescer.push(scripted.issue(&mut pause)));
        }
        if let Some(input) = pause.apply(input) {
            spans.extend(coalescer.push(filter.apply(input)));
        }
    }
    spans.extend(coalescer.finish());
    spans
}

/// One tab-separated line per span. Text from windows is quoted and escaped.
fn render(spans: &[RawSpan]) -> String {
    let mut out = String::from("start\tend\tzone\tstate\tapp\ttitle\tdocument\turl\tsignals\n");
    for raw in spans {
        let zone = raw.span.zone();
        let zone = zone.iana_name().map_or_else(
            || zone.offset_seconds_at(raw.span.end()).to_string(),
            str::to_owned,
        );
        write!(
            out,
            "{}\t{}\t{zone}\t{:?}",
            raw.span.start().instant(),
            raw.span.end(),
            raw.state
        )
        .expect("writing to a string");
        if let Some(content) = &raw.content {
            let signals = [
                (content.signals.call, "call"),
                (content.signals.fullscreen_video, "fullscreen_video"),
            ];
            let signals: Vec<&str> = signals
                .iter()
                .filter_map(|(on, name)| on.then_some(*name))
                .collect();
            write!(
                out,
                "\t{}\t{:?}\t{:?}\t{:?}\t{}",
                content.app.bundle_id,
                content.window_title.as_deref().unwrap_or(""),
                content
                    .document
                    .as_deref()
                    .map_or_else(String::new, |p| p.display().to_string()),
                content.url.as_ref().map_or("", |u| u.as_str()),
                signals.join(",")
            )
            .expect("writing to a string");
        }
        out.push('\n');
    }
    out
}

#[test]
fn every_fixture_replays_to_its_expected_spans() {
    for (name, scripted) in &FIXTURES {
        let actual = render(&replay(name, scripted.as_ref()));
        let path = fixtures().join(format!("{name}.spans.tsv"));
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(&path, &actual).expect("fixture is writable");
        }
        let expected = std::fs::read_to_string(&path).expect("expected span list is checked in");
        assert_eq!(actual, expected, "{name}");
    }
}

#[test]
fn every_recording_in_the_fixtures_is_tested() {
    let mut found: Vec<String> = std::fs::read_dir(fixtures())
        .expect("fixtures directory")
        .map(|entry| entry.expect("readable entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == "jsonl"))
        .map(|path| path.file_stem().expect("a name").display().to_string())
        .collect();
    found.sort();
    let mut tested: Vec<String> = FIXTURES
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    tested.sort();
    assert_eq!(found, tested);
}

const HEADER: &str = r#"{"format":"horarium-replay","version":3}"#;
const SNAPSHOT: &str = r#"{"type":"snapshot","at":"2027-03-01T08:00:00Z","zone":"Europe/Madrid","mono_ms":0,"idle_ms":0,"state":"active","app":{"bundle_id":"com.example.editor","name":"Example Editor"}}"#;

fn read(text: &str) -> Result<ReplayCollector, ReplayError> {
    ReplayCollector::from_reader(text.as_bytes())
}

fn error(text: &str) -> String {
    read(text).expect_err("must be rejected").to_string()
}

#[test]
fn a_valid_recording_is_read() {
    let gap = r#"{"type":"gap","at":"2027-03-01T08:00:05.250Z","offset_seconds":3600,"mono_ms":5250,"idle_ms":0}"#;
    let collector = read(&format!("{HEADER}\n{SNAPSHOT}\n{gap}\n")).expect("valid");
    assert_eq!(collector.inputs().len(), 2);
    assert_eq!(
        collector.permissions(),
        PermissionReport {
            accessibility: Permission::NotRequired,
            automation: Vec::new(),
            private_unknown: Vec::new(),
        }
    );
}

#[test]
fn a_replay_reports_the_browsers_it_is_given_to_opt_in() {
    use horarium_collector_api::{PrivateUnknownBrowser, PrivateUnknownReason};

    let browsers = vec![
        PrivateUnknownBrowser {
            bundle_id: "com.apple.Safari".to_owned(),
            reason: PrivateUnknownReason::NoSignal,
            recorded: true,
        },
        PrivateUnknownBrowser {
            bundle_id: "com.brave.Browser".to_owned(),
            reason: PrivateUnknownReason::AutomationDeclined,
            recorded: false,
        },
    ];
    // The recording format carries no permissions: the fixture is a Safari
    // session, and the report is given with it.
    let collector = ReplayCollector::open(fixtures().join("safari-opted-in.jsonl"))
        .expect("fixture")
        .with_private_unknown(browsers.clone());
    let report = collector.permissions();
    assert_eq!(report.private_unknown, browsers);
    // The recording itself is delivered as before.
    assert_eq!(collector.inputs().len(), 3);
    assert_eq!(report.automation, []);
    assert_eq!(report.accessibility, Permission::NotRequired);
}

#[test]
fn an_unknown_major_version_is_rejected_clearly() {
    for version in ["4", "1", "2.5", "\"3\""] {
        // Whatever else a future header holds does not matter.
        let header = format!(r#"{{"format":"horarium-replay","version":{version},"new":true}}"#);
        let message = error(&format!("{header}\nanything\n"));
        assert!(
            message.contains("unsupported replay format version")
                && message.contains(version)
                && message.contains("supports version 3"),
            "{message}"
        );
    }
}

#[test]
fn a_file_without_a_header_is_rejected() {
    for text in [
        "",
        SNAPSHOT,
        r#"{"format":"other","version":1}"#,
        "not json",
    ] {
        assert!(
            matches!(read(text), Err(ReplayError::MissingHeader)),
            "{text}"
        );
    }
}

#[test]
fn invalid_lines_are_rejected_with_their_number() {
    let cases = [
        (r#""mono_ms":0"#, r#""mono_ms":0,"surprise":1"#),
        (
            r#""name":"Example Editor""#,
            r#""name":"Example Editor","x":1"#,
        ),
        (r#""mono_ms":0"#, r#""mono_ms":0,"signals":{"cal":true}"#),
        (r#""type":"snapshot""#, r#""type":"pause""#),
        (r#""state":"active""#, r#""state":"idle""#),
        (r#""idle_ms":0,"#, ""),
        (r#""zone":"Europe/Madrid","#, ""),
        (
            r#""zone":"Europe/Madrid""#,
            r#""zone":"Europe/Madrid","offset_seconds":0"#,
        ),
        (r#""zone":"Europe/Madrid""#, r#""zone":"Nowhere/Town""#),
        ("08:00:00Z", "08:00:00+01:00"),
        (r#""mono_ms":0"#, r#""mono_ms":0,"url":"not a url""#),
    ];
    for (from, to) in cases {
        let line = SNAPSHOT.replace(from, to);
        assert_ne!(line, SNAPSHOT);
        let message = error(&format!("{HEADER}\n{SNAPSHOT}\n{line}\n"));
        assert!(message.starts_with("line 3: "), "{to}: {message}");
    }
    assert!(error(&format!("{HEADER}\n\n{SNAPSHOT}\n")).starts_with("line 2: "));
    assert!(error(r#"{"format":"horarium-replay","version":3,"x":1}"#).starts_with("line 1: "));
}

#[test]
fn a_line_that_is_not_utf8_is_rejected_with_its_number() {
    let mut bytes = format!("{HEADER}\n{SNAPSHOT}\n").into_bytes();
    bytes.extend_from_slice(b"{\"type\":\"gap\",\xff}\n");
    let rejected = ReplayCollector::from_reader(bytes.as_slice()).expect_err("must be rejected");
    assert!(
        matches!(rejected, ReplayError::Line { number: 3, .. }),
        "{rejected:?}"
    );
    assert!(
        rejected.to_string().starts_with("line 3: not UTF-8"),
        "{rejected}"
    );

    let rejected = ReplayCollector::from_reader(&b"\xff\n"[..]).expect_err("must be rejected");
    assert!(
        matches!(rejected, ReplayError::Line { number: 1, .. }),
        "{rejected:?}"
    );
}

#[test]
fn a_method_field_is_read_and_a_missing_one_is_none() {
    let with = SNAPSHOT.replace(
        r#""name":"Example Editor"}"#,
        r#""name":"Example Editor"},"method_field":"a project""#,
    );
    let collector = read(&format!("{HEADER}\n{with}\n{SNAPSHOT}\n")).expect("valid");
    let fields: Vec<_> = collector
        .inputs()
        .iter()
        .map(|input| match input {
            horarium_collector_api::Input::Snapshot(s) => s.method_field.clone(),
            other @ horarium_collector_api::Input::Gap { .. } => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(fields, [Some("a project".to_owned()), None]);
}

#[test]
fn a_recording_of_the_previous_version_is_rejected() {
    let old = r#"{"format":"horarium-replay","version":2}"#;
    let message = error(&format!("{old}\n{SNAPSHOT}\n"));
    assert!(
        message.contains("unsupported replay format version 2"),
        "{message}"
    );
}

#[test]
fn a_replay_reports_its_clocks_at_its_last_input() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/replay/excluded-app.jsonl");
    let moment = ReplayCollector::open(path)
        .expect("fixture")
        .moment()
        .expect("a recording has a last input");
    assert_eq!(moment.at.instant().to_string(), "2027-03-01T08:02:30Z");
    assert_eq!(moment.mono, MonotonicInstant::new(Duration::from_secs(150)));
    assert_eq!(moment.idle_for, Duration::ZERO);
}
