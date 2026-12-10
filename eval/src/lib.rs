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
/// With `few_shot` above 0, a request carries up to that many examples per
/// project, taken from the days before the scored one (see
/// [`prompt::examples`]).
///
/// # Errors
///
/// Refuses a dataset whose days are not in strictly increasing date order
/// (see [`Dataset::check_order`]): examples would come from later days.
/// Stops when [`MAX_TRANSPORT_ERRORS_IN_A_ROW`] requests in a row get no
/// response. A partial run is not reported: its metrics would cover only part
/// of the dataset.
pub fn run(
    client: &Client,
    dataset: &Dataset,
    model: &str,
    few_shot: usize,
) -> Result<Vec<Decision>, String> {
    dataset.check_order()?;
    let mut decisions = Vec::new();
    let mut transport_errors = 0;
    for (index, day) in dataset.days.iter().enumerate() {
        // Checked above: this slice ends before the scored day.
        let earlier = &dataset.days[..index];
        for group in &day.groups {
            let examples = prompt::examples(&dataset.projects, earlier, &group.entity, few_shot);
            let request = prompt::request(model, &dataset.projects, &examples, group);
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
            let mut decision = Decision::new(
                &day.date,
                &group.entity,
                group.seconds(),
                &group.gold,
                outcome,
                latency_ms,
            );
            decision.examples = examples.len();
            decisions.push(decision);
        }
    }
    Ok(decisions)
}
