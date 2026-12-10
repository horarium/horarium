//! `horarium-macos-probe`: the Stage 0 check P1. See the crate's README.

use std::process::ExitCode;

use horarium_collector_macos::{Options, USAGE, UsageError};

fn main() -> ExitCode {
    match Options::parse(std::env::args().skip(1)) {
        Ok(options) if options.help => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ok(options) => run(&options),
        Err(UsageError(message)) => {
            eprintln!("{message}\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

#[cfg(target_os = "macos")]
fn run(options: &Options) -> ExitCode {
    match horarium_collector_macos::macos::run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cannot write the output: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn run(_: &Options) -> ExitCode {
    eprintln!("horarium-macos-probe runs only on macOS");
    ExitCode::FAILURE
}
