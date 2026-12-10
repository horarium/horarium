//! Measurement of task T1, "assign to a project" (architecture §9, roadmap
//! Stage 0 check P2): dataset → model → metrics.
//!
//! This is a development tool, not product code.

use std::time::Instant;

pub mod client;
pub mod dataset;
pub mod prompt;
pub mod report;
pub mod timing;

use client::{Client, RequestError};
use dataset::Dataset;
use report::Decision;

/// After this many requests in a row without a response, the server is taken
/// to be down and the run stops: otherwise an unreachable endpoint costs one
/// full timeout per group before anyone learns of it.
pub const MAX_TRANSPORT_ERRORS_IN_A_ROW: usize = 3;

/// Asks the model once per entity per day, one request at a time.
///
/// # Errors
///
/// Stops when [`MAX_TRANSPORT_ERRORS_IN_A_ROW`] requests in a row get no
/// response. A partial run is not reported: its metrics would cover only part
/// of the dataset.
pub fn run(client: &Client, dataset: &Dataset, model: &str) -> Result<Vec<Decision>, String> {
    let mut decisions = Vec::new();
    let mut transport_errors = 0;
    for day in &dataset.days {
        for group in &day.groups {
            let request = prompt::request(model, &dataset.projects, group);
            let started = Instant::now();
            let outcome = client.ask(&request, &dataset.projects);
            let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            if let Err(RequestError::Transport(error)) = &outcome {
                transport_errors += 1;
                if transport_errors == MAX_TRANSPORT_ERRORS_IN_A_ROW {
                    return Err(format!(
                        "stopped: {transport_errors} requests in a row got no response \
                         (last: {error}); is the server running, and is --timeout-secs \
                         long enough?"
                    ));
                }
            } else {
                transport_errors = 0;
            }
            decisions.push(Decision::new(
                &day.date,
                &group.entity,
                group.seconds(),
                &group.gold,
                outcome,
                latency_ms,
            ));
        }
    }
    Ok(decisions)
}
