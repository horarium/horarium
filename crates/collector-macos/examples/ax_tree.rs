//! Prints the Accessibility tree of one window, with titles, values and
//! descriptions masked by default. See the crate's README.

use std::process::ExitCode;

#[cfg(target_os = "macos")]
fn main() -> ExitCode {
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned());
    horarium_collector_macos::ax_tree::run(args)
}

#[cfg(not(target_os = "macos"))]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    match horarium_collector_macos::ax_tree::Options::parse(args) {
        Ok(options) if options.help => {
            println!("{}", horarium_collector_macos::ax_tree::USAGE);
            ExitCode::SUCCESS
        }
        Ok(_) => {
            eprintln!("this example runs only on macOS");
            ExitCode::FAILURE
        }
        Err(horarium_collector_macos::ax_tree::UsageError(message)) => {
            eprintln!("{message}\n{}", horarium_collector_macos::ax_tree::USAGE);
            ExitCode::from(2)
        }
    }
}
