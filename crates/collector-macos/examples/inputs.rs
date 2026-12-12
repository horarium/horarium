//! Prints the inputs of `MacCollector` and the spans the coalescer makes of
//! them, one JSON line each, to check it on a Mac. The spans still open when
//! the run ends are printed last. The output is real activity: see the crate's
//! README.

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    use std::io::Write;
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use horarium_collector_api::{Coalescer, Collector, Input, RawSpan};
    use horarium_collector_macos::{MacCollector, request_accessibility, run_main_loop, text};
    use serde_json::json;

    let seconds = std::env::args()
        .nth(1)
        .map_or(Ok(600), |arg| arg.parse::<u32>());
    let Ok(seconds) = seconds else {
        eprintln!("usage: inputs [SECONDS]");
        return std::process::ExitCode::from(2);
    };
    if !request_accessibility() {
        eprintln!("Accessibility is not granted: titles and documents are missing until it is.");
    }

    let span_line = |raw: &RawSpan| {
        json!({
            "span": format!("{:?}", raw.state),
            "start": raw.span.start().instant().to_string(),
            "end": raw.span.end().to_string(),
            "bundle_id": raw.content.as_ref().and_then(|c| text(&c.app.bundle_id)),
            "window_title": raw
                .content
                .as_ref()
                .and_then(|c| c.window_title.as_deref())
                .and_then(text),
        })
    };

    // Shared with `main`, which flushes the open spans at the end.
    let coalescer = Arc::new(Mutex::new(Coalescer::default()));
    let pushed = Arc::clone(&coalescer);
    let started = Instant::now();
    let sink = move |input: Input| {
        let spans = pushed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(input.clone());
        let after = started.elapsed().as_secs_f64();
        let line = match input {
            Input::Snapshot(s) => json!({
                "after": after,
                "state": format!("{:?}", s.state),
                "zone": s.at.zone().iana_name(),
                "idle_seconds": s.idle_for.as_secs_f64(),
                // `text` keeps control characters away from the terminal.
                "bundle_id": text(&s.app.bundle_id),
                "app_name": text(&s.app.name),
                "window_title": s.window_title.as_deref().and_then(text),
                "document": s.document.as_deref().and_then(|d| text(&d.to_string_lossy())),
            }),
            Input::Gap { .. } => json!({ "after": after, "gap": true }),
        };
        // A reader that went away is no reason to panic on the sampling thread.
        let _ = writeln!(std::io::stdout(), "{line}");
        for span in &spans {
            let _ = writeln!(std::io::stdout(), "{}", span_line(span));
        }
    };

    let mut collector = MacCollector::new();
    if let Err(error) = collector.subscribe(Box::new(sink)) {
        eprintln!("{error}");
        return std::process::ExitCode::FAILURE;
    }
    run_main_loop(Duration::from_secs(seconds.into()));
    // Dropping the collector stops sampling and sends its closing gap, so no
    // input can reach the coalescer after `finish`.
    drop(collector);
    let open = coalescer
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .finish();
    for span in &open {
        let _ = writeln!(std::io::stdout(), "{}", span_line(span));
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("this example runs only on macOS");
    std::process::ExitCode::FAILURE
}
