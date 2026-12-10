//! Converts a Timing JSON export into an evaluation dataset. See
//! `eval/README.md`, "Importing a Timing export".

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use eval::dataset::Dataset;
use eval::timing::{self, Record, Unlabeled};

const USAGE: &str = "usage: import-timing --input <export.json> --out <dir> \
[--unlabeled skip|none] [--utc-offset <+HH:MM>] [--name <name>]";

const FLAGS: [&str; 5] = ["--input", "--out", "--unlabeled", "--utc-offset", "--name"];

struct Args {
    input: PathBuf,
    out: PathBuf,
    unlabeled: Unlabeled,
    utc_offset_minutes: i32,
    name: String,
}

fn parse_args(mut args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut input = None;
    let mut out = None;
    let mut unlabeled = Unlabeled::Skip;
    let mut utc_offset_minutes = 0;
    let mut name = "timing-import".to_string();
    while let Some(flag) = args.next() {
        if !FLAGS.contains(&flag.as_str()) {
            return Err(format!("unknown argument {flag}\n{USAGE}"));
        }
        let value = args
            .next()
            .filter(|value| !FLAGS.contains(&value.as_str()))
            .ok_or_else(|| format!("{flag} needs a value\n{USAGE}"))?;
        match flag.as_str() {
            "--input" => input = Some(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            "--unlabeled" => {
                unlabeled = match value.as_str() {
                    "skip" => Unlabeled::Skip,
                    "none" => Unlabeled::None,
                    _ => return Err(format!("--unlabeled must be skip or none\n{USAGE}")),
                };
            }
            "--utc-offset" => {
                utc_offset_minutes = timing::parse_offset(&value)
                    .ok_or("--utc-offset must look like +01:00 or -05:30")?;
            }
            "--name" => name = value,
            _ => return Err(format!("unknown argument {flag}\n{USAGE}")),
        }
    }
    Ok(Args {
        input: input.ok_or(USAGE)?,
        out: out.ok_or(USAGE)?,
        unlabeled,
        utc_offset_minutes,
        name,
    })
}

/// Creates a directory readable by its owner only, where the system has such
/// permissions: the dataset holds window titles.
fn create_private_dir(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

fn write_private(path: &Path, text: &str) -> Result<(), String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn to_json<T: serde::Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string_pretty(value)
        .map(|json| json + "\n")
        .map_err(|e| e.to_string())
}

fn run(args: &Args) -> Result<(), String> {
    // Refuse to mix a new import with the days of an earlier one.
    match fs::read_dir(&args.out) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                return Err(format!("{} exists and is not empty", args.out.display()));
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot read {}: {e}", args.out.display())),
    }

    let text = fs::read_to_string(&args.input)
        .map_err(|e| format!("cannot read {}: {e}", args.input.display()))?;
    // serde_json's message gives a line and column, never the content.
    let records: Vec<Record> = serde_json::from_str(&text).map_err(|e| {
        format!(
            "{} is not a Timing JSON export (an array of records): {e}",
            args.input.display()
        )
    })?;
    let import = timing::import(
        &records,
        args.unlabeled,
        args.utc_offset_minutes,
        &args.name,
    )?;

    let days_dir = args.out.join("days");
    create_private_dir(&days_dir)
        .map_err(|e| format!("cannot create {}: {e}", days_dir.display()))?;
    write_private(
        &args.out.join("dataset.json"),
        &to_json(&import.manifest())?,
    )?;
    for day in &import.days {
        write_private(&days_dir.join(format!("{}.json", day.date)), &to_json(day)?)?;
    }
    write_private(
        &args.out.join("import-summary.json"),
        &to_json(&import.summary)?,
    )?;

    // The runner must accept what was written.
    Dataset::load(&args.out).map_err(|e| format!("the written dataset does not load: {e}"))?;

    let s = &import.summary;
    #[allow(clippy::cast_precision_loss)]
    let hours = s.seconds as f64 / 3600.0;
    eprintln!(
        "{} days, {} groups, {} projects, {hours:.1} h; purity ceiling {:.1}%",
        s.days,
        s.groups,
        import.projects.len(),
        s.purity_ceiling * 100.0
    );
    Ok(())
}

fn main() -> ExitCode {
    match parse_args(std::env::args().skip(1)).and_then(|args| run(&args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Unlabeled, parse_args};

    fn parse(args: &[&str]) -> Result<super::Args, String> {
        parse_args(args.iter().map(ToString::to_string))
    }

    #[test]
    fn reads_every_flag() {
        let args = parse(&[
            "--input",
            "e.json",
            "--out",
            "d",
            "--unlabeled",
            "none",
            "--utc-offset",
            "+01:00",
            "--name",
            "n",
        ])
        .expect("valid arguments");
        assert_eq!(args.input.to_str(), Some("e.json"));
        assert_eq!(args.out.to_str(), Some("d"));
        assert_eq!(args.unlabeled, Unlabeled::None);
        assert_eq!(args.utc_offset_minutes, 60);
        assert_eq!(args.name, "n");
    }

    #[test]
    fn defaults_and_errors() {
        let args = parse(&["--input", "e.json", "--out", "d"]).expect("valid arguments");
        assert_eq!(args.unlabeled, Unlabeled::Skip);
        assert_eq!(args.utc_offset_minutes, 0);
        assert!(parse(&["--input", "e.json"]).is_err());
        assert!(parse(&["--input", "e.json", "--out", "d", "--unlabeled", "keep"]).is_err());
        assert!(parse(&["--input", "e.json", "--out", "d", "--utc-offset", "1"]).is_err());
        assert!(parse(&["--input", "--out", "d"]).is_err());
        let err = parse(&["--input", "e.json", "--out", "d", "--unlabeled", "keep"])
            .err()
            .expect("an error");
        assert!(err.ends_with(super::USAGE));
    }

    #[test]
    fn a_value_may_start_with_dashes() {
        let args = parse(&["--input", "--e.json", "--out", "d", "--name", "--n"])
            .expect("valid arguments");
        assert_eq!(args.input.to_str(), Some("--e.json"));
        assert_eq!(args.name, "--n");
    }
}
