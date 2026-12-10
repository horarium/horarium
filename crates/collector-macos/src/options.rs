use std::time::Duration;

/// How to call the probe.
pub const USAGE: &str = "usage: horarium-macos-probe [--duration SECONDS]";

/// Command line of the probe.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Stop after this long; run until interrupted when absent.
    pub duration: Option<Duration>,
    /// Print [`USAGE`] and do nothing else.
    pub help: bool,
}

/// The command line could not be understood.
#[derive(Debug, PartialEq, Eq)]
pub struct UsageError(pub String);

impl Options {
    /// Parses the arguments that follow the program name. `--help` or `-h`
    /// stops the parsing: whatever follows it is ignored.
    ///
    /// # Errors
    ///
    /// An unknown argument, or `--duration` without a positive number of whole
    /// seconds.
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, UsageError> {
        let mut options = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--help" | "-h" => {
                    return Ok(Self {
                        help: true,
                        ..Self::default()
                    });
                }
                "--duration" => {
                    let seconds = args
                        .next()
                        .and_then(|value| value.parse::<u32>().ok())
                        .filter(|&seconds| seconds > 0)
                        .ok_or_else(|| {
                            UsageError("--duration needs a positive number of seconds".into())
                        })?;
                    options.duration = Some(Duration::from_secs(seconds.into()));
                }
                other => return Err(UsageError(format!("unknown argument: {other}"))),
            }
        }
        Ok(options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, UsageError> {
        Options::parse(args.iter().map(ToString::to_string))
    }

    #[test]
    fn no_arguments_runs_until_interrupted() {
        assert_eq!(parse(&[]), Ok(Options::default()));
    }

    #[test]
    fn duration_is_in_seconds() {
        let options = parse(&["--duration", "600"]).unwrap();
        assert_eq!(options.duration, Some(Duration::from_mins(10)));
    }

    #[test]
    fn help_stops_the_parsing() {
        for args in [
            &["--help"][..],
            &["-h", "--bogus"],
            &["--duration", "5", "--help", "x"],
        ] {
            assert_eq!(
                parse(args),
                Ok(Options {
                    help: true,
                    ..Options::default()
                }),
                "{args:?}"
            );
        }
        assert!(parse(&["--bogus", "--help"]).is_err());
    }

    #[test]
    fn bad_arguments_are_errors() {
        for args in [
            &["--duration"][..],
            &["--duration", "0"],
            &["--duration", "ten"],
            &["--duration", "-1"],
            &["--verbose"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }
}
