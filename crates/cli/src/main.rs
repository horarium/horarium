//! `horarium`: the command line tool.

use std::io;
use std::process::ExitCode;

use horarium_model::{Timestamp, UtcInstant, Zone};
use jiff::tz::TimeZone;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let code = horarium_cli::run(
        &args,
        std::env::var_os("HOME").as_deref(),
        &now(),
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    );
    ExitCode::from(code)
}

/// The system time in the system's zone; a fixed offset if the zone has no name
/// that the bundled database knows.
fn now() -> Timestamp {
    let instant = UtcInstant::now();
    let system = TimeZone::system();
    let zone = system
        .iana_name()
        .and_then(|name| Zone::iana(name).ok())
        .or_else(|| Zone::fixed(system.to_offset(instant).seconds()).ok())
        .expect("a system offset is within the supported range");
    Timestamp::new(instant, zone)
}
