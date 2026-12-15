//! Command line of the evaluation harness. See `eval/README.md`.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use eval::FewShotScope;
use eval::client::Client;
use eval::dataset::Dataset;
use eval::prompt;
use eval::report::{Report, Run};

const USAGE: &str = "usage: eval --dataset <dir> --endpoint <url> [--model <name>] \
[--few-shot <k>] [--few-shot-scope all|seen] [--history-rules <min_days>] [--threshold <0..1>] [--timeout-secs <n>] [--out <file>]";

const FLAGS: [&str; 9] = [
    "--dataset",
    "--endpoint",
    "--model",
    "--few-shot",
    "--few-shot-scope",
    "--history-rules",
    "--threshold",
    "--timeout-secs",
    "--out",
];

/// How many links to missing files `prepare` follows, as Linux's `ELOOP` limit.
const MAX_LINKS: usize = 40;

struct Args {
    dataset: PathBuf,
    endpoint: String,
    model: String,
    few_shot: usize,
    few_shot_scope: FewShotScope,
    history_rules: Option<usize>,
    threshold: f64,
    timeout: Duration,
    out: Option<PathBuf>,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut dataset = None;
    let mut endpoint = None;
    let mut model = "default".to_string();
    let mut few_shot = 0;
    let mut few_shot_scope = FewShotScope::All;
    let mut history_rules = None;
    let mut threshold = 0.8;
    let mut timeout_secs = 120;
    let mut out = None;
    while let Some(flag) = args.next() {
        if !FLAGS.contains(&flag.as_str()) {
            return Err(format!("unknown argument {flag}\n{USAGE}"));
        }
        // Every flag takes a value, and no value starts with `--`: a flag in
        // its place means the value was left out.
        let value = args
            .next()
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| format!("{flag} needs a value\n{USAGE}"))?;
        match flag.as_str() {
            "--dataset" => dataset = Some(PathBuf::from(value)),
            "--endpoint" => endpoint = Some(value),
            "--model" => model = value,
            "--few-shot" => {
                few_shot = value
                    .parse()
                    .map_err(|_| "--few-shot must be a non-negative integer")?;
            }
            "--few-shot-scope" => {
                few_shot_scope = match value.as_str() {
                    "all" => FewShotScope::All,
                    "seen" => FewShotScope::Seen,
                    _ => return Err("--few-shot-scope must be all or seen".into()),
                };
            }
            "--history-rules" => {
                history_rules = Some(
                    value
                        .parse()
                        .ok()
                        .filter(|days| *days > 0)
                        .ok_or("--history-rules must be a positive integer")?,
                );
            }
            "--threshold" => {
                threshold = value
                    .parse()
                    .ok()
                    .filter(|t| (0.0..=1.0).contains(t))
                    .ok_or("--threshold must be a number from 0 to 1")?;
            }
            "--timeout-secs" => {
                timeout_secs = value
                    .parse()
                    .ok()
                    .filter(|s| *s > 0)
                    .ok_or("--timeout-secs must be a positive integer")?;
            }
            "--out" => out = Some(PathBuf::from(value)),
            _ => return Err(format!("unknown argument {flag}\n{USAGE}")),
        }
    }
    Ok(Args {
        dataset: dataset.ok_or(USAGE)?,
        endpoint: endpoint.ok_or(USAGE)?,
        model,
        few_shot,
        few_shot_scope,
        history_rules,
        threshold,
        timeout: Duration::from_secs(timeout_secs),
        out,
    })
}

/// Creates the parent directories and checks that the file can be opened for
/// writing, without truncating an earlier report. A file that did not exist is
/// removed again, so a run that stops early leaves no empty report behind.
fn prepare(out: &Path) -> io::Result<()> {
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)?;
    }
    // `create_new` creates the file and reports it in one step, so only a file
    // this run created is removed, never one another process made meanwhile.
    // It refuses any symlink, so a link to a missing file is followed by hand.
    let mut path = out.to_path_buf();
    for _ in 0..MAX_LINKS {
        match OpenOptions::new().append(true).create_new(true).open(&path) {
            // Failing here is deliberate: an empty file that cannot be removed
            // would break the promise that a stopped run leaves no report.
            Ok(_) => return fs::remove_file(&path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        match OpenOptions::new().append(true).open(&path) {
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // A link to a missing file. A relative target is relative to
                // the link's directory; `join` keeps an absolute one as it is.
                let target = fs::read_link(&path)?;
                path = path.parent().unwrap_or(Path::new("")).join(target);
            }
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("too many levels of symbolic links"))
}

/// Returns whether at least one request got a valid answer.
fn evaluate(args: &Args) -> Result<bool, String> {
    let dataset = Dataset::load(&args.dataset)?;
    let client = Client::new(&args.endpoint, args.timeout)?;
    // Fail before the run, not after it, when the report has nowhere to go.
    if let Some(out) = &args.out {
        prepare(out).map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    }

    let decisions = eval::run(
        &client,
        &dataset,
        &args.model,
        args.few_shot,
        args.few_shot_scope,
        args.history_rules,
    )?;
    let run = Run {
        dataset: &dataset.name,
        endpoint: &args.endpoint,
        model: &args.model,
        prompt_version: prompt::VERSION,
        few_shot: args.few_shot,
        few_shot_scope: args.few_shot_scope,
        history_min_days: args.history_rules,
        threshold: args.threshold,
    };
    let report = Report::new(&run, decisions);
    let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    match &args.out {
        Some(out) => fs::write(out, json + "\n")
            .map_err(|e| format!("cannot write {}: {e}", out.display()))?,
        // `println!` would panic on a closed pipe or a full disk.
        None => writeln!(io::stdout(), "{json}")
            .map_err(|e| format!("cannot write the report to standard output: {e}"))?,
    }

    eprintln!(
        "{} requests, {} errors, {:.1}% of time correct",
        report.requests,
        report.errors.count,
        report.time_correct.share * 100.0
    );
    Ok(report.errors.count < report.requests)
}

fn main() -> ExitCode {
    match parse_args(std::env::args().skip(1)).and_then(|args| evaluate(&args)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("no request got a valid answer; see `error` in the report");
            ExitCode::FAILURE
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FewShotScope, parse_args};

    fn parse(args: &[&str]) -> Result<super::Args, String> {
        parse_args(args.iter().map(ToString::to_string))
    }

    #[test]
    fn reads_every_flag() {
        let args = parse(&[
            "--dataset",
            "d",
            "--endpoint",
            "http://127.0.0.1:8080",
            "--model",
            "m",
            "--few-shot",
            "3",
            "--few-shot-scope",
            "seen",
            "--history-rules",
            "2",
            "--threshold",
            "0.5",
            "--timeout-secs",
            "7",
            "--out",
            "o.json",
        ])
        .expect("valid arguments");
        assert_eq!(args.dataset.to_str(), Some("d"));
        assert_eq!(args.endpoint, "http://127.0.0.1:8080");
        assert_eq!(args.model, "m");
        assert_eq!(args.few_shot, 3);
        assert_eq!(args.few_shot_scope, FewShotScope::Seen);
        assert_eq!(args.history_rules, Some(2));
        assert!((args.threshold - 0.5).abs() < f64::EPSILON);
        assert_eq!(args.timeout.as_secs(), 7);
        assert_eq!(args.out.as_deref().and_then(|p| p.to_str()), Some("o.json"));
    }

    #[test]
    fn a_flag_without_its_value_is_not_taken_as_the_value() {
        let error = parse(&["--dataset", "--endpoint", "http://127.0.0.1:8080"])
            .err()
            .expect("missing value");
        assert!(error.starts_with("--dataset needs a value"), "{error}");
    }

    #[test]
    fn a_trailing_unknown_flag_is_reported_as_unknown() {
        let error = parse(&["--dataset", "d", "--verbose"])
            .err()
            .expect("unknown flag");
        assert!(error.starts_with("unknown argument --verbose"), "{error}");
    }

    #[test]
    fn history_rules_needs_a_positive_integer() {
        for value in ["0", "-1", "x"] {
            let error = parse(&["--history-rules", value]).err().expect("refused");
            assert!(error.starts_with("--history-rules must be"), "{error}");
        }
    }

    #[test]
    fn few_shot_scope_is_all_or_seen() {
        assert_eq!(
            parse(&["--dataset", "d", "--endpoint", "e"])
                .expect("valid")
                .few_shot_scope,
            FewShotScope::All
        );
        let error = parse(&["--few-shot-scope", "new"]).err().expect("refused");
        assert!(error.starts_with("--few-shot-scope must be"), "{error}");
    }

    #[test]
    fn a_trailing_known_flag_needs_a_value() {
        let error = parse(&["--dataset"]).err().expect("missing value");
        assert!(error.starts_with("--dataset needs a value"), "{error}");
    }
}
