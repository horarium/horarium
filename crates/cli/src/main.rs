//! `horarium`: the command line tool.

use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let code = horarium_cli::run(
        &args,
        std::env::var_os("HOME").as_deref(),
        &horarium_cli::system_now(),
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    );
    ExitCode::from(code)
}
