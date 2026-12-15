//! Measurement of task T1, "assign to a project" (architecture §9, roadmap
//! Stage 0 check P2): dataset → model → metrics.
//!
//! This is a development tool, not product code.

use std::time::Instant;

pub mod client;
pub mod dataset;
pub mod history;
pub mod prompt;
pub mod report;
pub mod timing;

use serde::Serialize;

use client::{Client, RequestError};
use dataset::Dataset;
use history::Rules;
use report::{Decision, Source};

/// After this many requests in a row without a response, the server is taken
/// to be down and the run stops: otherwise an unreachable endpoint costs one
/// full timeout per group before anyone learns of it.
pub const MAX_TRANSPORT_ERRORS_IN_A_ROW: usize = 3;

/// For which requests `few_shot` examples are sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FewShotScope {
    /// For every request.
    #[default]
    All,
    /// Only when an earlier day labeled the scored entity. An entity the user
    /// has not labeled yet is asked without examples, because examples made
    /// the model worse on new entities.
    Seen,
}

/// Asks the model once per entity per day, one request at a time.
///
/// With `history_min_days` set, an entity that at least that many earlier days
/// always gave the same project is assigned to it without a request (see
/// [`history::Rules`]); the model sees the rest. At least 1 day is required.
///
/// With `few_shot` above 0, a request carries up to that many examples per
/// project, taken from the days before the scored one (see
/// [`prompt::examples`]). With [`FewShotScope::Seen`] only a request for an
/// entity that an earlier day labeled carries them.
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
    scope: FewShotScope,
    history_min_days: Option<usize>,
) -> Result<Vec<Decision>, String> {
    if history_min_days == Some(0) {
        return Err("the history step needs at least 1 earlier day".into());
    }
    dataset.check_order()?;
    let mut rules = Rules::default();
    let mut decisions = Vec::new();
    let mut transport_errors = 0;
    for (index, day) in dataset.days.iter().enumerate() {
        // Checked above: this slice ends before the scored day.
        let earlier = &dataset.days[..index];
        for group in &day.groups {
            if let Some(project) = history_min_days.and_then(|n| rules.project(&group.entity, n)) {
                decisions.push(Decision::from_history(
                    &day.date,
                    &group.entity,
                    group.seconds(),
                    &group.gold,
                    project,
                ));
                continue;
            }
            let few_shot = match scope {
                FewShotScope::Seen if !rules.has_seen(&group.entity) => 0,
                _ => few_shot,
            };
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
            decision.source = history_min_days.map(|_| Source::Model);
            decisions.push(decision);
        }
        // Only now: the scored day never makes a rule for itself.
        rules.learn(day);
    }
    Ok(decisions)
}
