//! Prints the inputs of `MacCollector`, one JSON line each, to check it on a
//! Mac. The output is real activity: see the crate's README.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    use std::io::Write;
    use std::time::{Duration, Instant};

    use horarium_collector_api::{Collector, Input};
    use horarium_collector_macos::{
        MacCollector, UnknownPrivate, request_accessibility, run_main_loop, text, web_url,
    };
    use serde_json::json;

    // `inputs permissions` prints the permission report and nothing else.
    if std::env::args().nth(1).as_deref() == Some("permissions") {
        println!("{:#?}", MacCollector::default().permissions());
        return std::process::ExitCode::SUCCESS;
    }

    // Records browser windows that may be private, to check Safari, Firefox
    // and a declined Automation.
    let unknown_private = match std::env::args().nth(2).as_deref() {
        None => UnknownPrivate::Withhold,
        Some("record-unknown") => UnknownPrivate::Record,
        Some(_) => {
            eprintln!("usage: inputs [SECONDS [record-unknown] | permissions]");
            return std::process::ExitCode::from(2);
        }
    };
    let seconds = std::env::args()
        .nth(1)
        .map_or(Ok(600), |arg| arg.parse::<u32>());
    let Ok(seconds) = seconds else {
        eprintln!("usage: inputs [SECONDS [record-unknown] | permissions]");
        return std::process::ExitCode::from(2);
    };
    if !request_accessibility() {
        eprintln!("Accessibility is not granted: titles and documents are missing until it is.");
    }

    let started = Instant::now();
    let sink = move |input: Input| {
        let after = started.elapsed().as_secs_f64();
        let line = match input {
            // Of a private window only the fact is printed.
            Input::Snapshot(s) if s.private => json!({ "after": after, "private": true }),
            Input::Snapshot(s) => json!({
                "after": after,
                "zone": s.at.zone().iana_name(),
                "idle_seconds": s.idle_for.as_secs_f64(),
                // `text` keeps control characters away from the terminal.
                "bundle_id": text(&s.app.bundle_id),
                "app_name": text(&s.app.name),
                "window_title": s.window_title.as_deref().and_then(text),
                "document": s.document.as_deref().and_then(|d| text(&d.to_string_lossy())),
                // Without credentials, query string and fragment.
                "url": s.url.as_ref().and_then(|u| web_url(u.as_str())),
            }),
            Input::Gap { .. } => json!({ "after": after, "gap": true }),
        };
        // A reader that went away is no reason to panic on the sampling thread.
        let _ = writeln!(std::io::stdout(), "{line}");
    };

    let mut collector = MacCollector::new(unknown_private);
    if let Err(error) = collector.subscribe(Box::new(sink)) {
        eprintln!("{error}");
        return std::process::ExitCode::FAILURE;
    }
    run_main_loop(Duration::from_secs(seconds.into()));
    std::process::ExitCode::SUCCESS
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("this example runs only on macOS");
    std::process::ExitCode::FAILURE
}
