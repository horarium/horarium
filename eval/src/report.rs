//! Metrics (architecture §9 "Quality measurement") and the JSON report.

use serde::Serialize;

use crate::client::RequestError;
use crate::dataset::{NEW, NONE};
use crate::prompt::Answer;

/// The outcome of the one request made for an entity on a day.
#[derive(Debug, Clone, Serialize)]
pub struct Decision {
    pub date: String,
    pub entity: String,
    pub seconds: u64,
    pub gold: String,
    /// `None` when the request failed; `error` then says why.
    pub project: Option<String>,
    pub confidence: Option<f64>,
    pub error: Option<RequestError>,
    pub latency_ms: u64,
    /// How many examples from earlier days the request carried.
    pub examples: usize,
}

impl Decision {
    #[must_use]
    pub fn new(
        date: &str,
        entity: &str,
        seconds: u64,
        gold: &str,
        outcome: Result<Answer, RequestError>,
        latency_ms: u64,
    ) -> Self {
        let (project, confidence, error) = match outcome {
            Ok(answer) => (Some(answer.project), Some(answer.confidence), None),
            Err(error) => (None, None, Some(error)),
        };
        Self {
            date: date.into(),
            entity: entity.into(),
            seconds,
            gold: gold.into(),
            project,
            confidence,
            error,
            latency_ms,
            examples: 0,
        }
    }

    fn is_correct(&self) -> bool {
        self.project.as_deref() == Some(self.gold.as_str())
    }

    /// An answer that "Assign confident" would apply: a real project at or above
    /// the threshold. "none" and "new" assign nothing.
    fn is_auto_assignment(&self, threshold: f64) -> bool {
        self.project
            .as_deref()
            .is_some_and(|p| p != NONE && p != NEW)
            && self.confidence.is_some_and(|c| c >= threshold)
    }
}

#[derive(Debug, Serialize)]
pub struct TimeCorrect {
    pub total_seconds: u64,
    pub correct_seconds: u64,
    /// Failed requests stay in the total and are never correct.
    pub share: f64,
}

#[derive(Debug, Serialize)]
pub struct AutoAssignments {
    pub threshold: f64,
    pub count: usize,
    pub seconds: u64,
    pub correct_seconds: u64,
    /// By time; `null` when nothing reached the threshold.
    pub precision: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct Errors {
    pub count: usize,
    pub seconds: u64,
}

#[derive(Debug, Serialize)]
pub struct DayLatency {
    pub date: String,
    pub requests: usize,
    pub latency_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct Latency {
    pub mean_day_ms: u64,
    pub max_day_ms: u64,
    pub days: Vec<DayLatency>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub dataset: String,
    pub endpoint: String,
    pub model: String,
    pub prompt_version: String,
    /// Examples allowed per project (`--few-shot`).
    pub few_shot: usize,
    pub requests: usize,
    pub time_correct: TimeCorrect,
    pub auto_assignments: AutoAssignments,
    pub errors: Errors,
    pub latency: Latency,
    pub decisions: Vec<Decision>,
}

/// What was measured; copied into the report.
pub struct Run<'a> {
    pub dataset: &'a str,
    pub endpoint: &'a str,
    pub model: &'a str,
    pub prompt_version: &'a str,
    pub few_shot: usize,
    pub threshold: f64,
}

#[allow(clippy::cast_precision_loss)] // Seconds stay far below 2^52.
fn ratio(part: u64, whole: u64) -> Option<f64> {
    (whole > 0).then(|| part as f64 / whole as f64)
}

fn seconds<'a>(decisions: impl Iterator<Item = &'a Decision>) -> u64 {
    decisions.map(|d| d.seconds).sum()
}

impl Report {
    /// `decisions` must be ordered by date.
    #[must_use]
    pub fn new(run: &Run<'_>, decisions: Vec<Decision>) -> Self {
        let total = seconds(decisions.iter());
        let correct = seconds(decisions.iter().filter(|d| d.is_correct()));

        let auto: Vec<&Decision> = decisions
            .iter()
            .filter(|d| d.is_auto_assignment(run.threshold))
            .collect();
        let auto_seconds = seconds(auto.iter().copied());
        let auto_correct = seconds(auto.iter().copied().filter(|d| d.is_correct()));

        let failed = || decisions.iter().filter(|d| d.error.is_some());
        let errors = Errors {
            count: failed().count(),
            seconds: seconds(failed()),
        };

        let days: Vec<DayLatency> = decisions
            .chunk_by(|a, b| a.date == b.date)
            .map(|day| DayLatency {
                date: day[0].date.clone(),
                requests: day.len(),
                latency_ms: day.iter().map(|d| d.latency_ms).sum(),
            })
            .collect();
        let all_days: u64 = days.iter().map(|d| d.latency_ms).sum();
        let latency = Latency {
            mean_day_ms: all_days.checked_div(days.len() as u64).unwrap_or(0),
            max_day_ms: days.iter().map(|d| d.latency_ms).max().unwrap_or(0),
            days,
        };

        Self {
            dataset: run.dataset.into(),
            endpoint: run.endpoint.into(),
            model: run.model.into(),
            prompt_version: run.prompt_version.into(),
            few_shot: run.few_shot,
            requests: decisions.len(),
            time_correct: TimeCorrect {
                total_seconds: total,
                correct_seconds: correct,
                share: ratio(correct, total).unwrap_or(0.0),
            },
            auto_assignments: AutoAssignments {
                threshold: run.threshold,
                count: auto.len(),
                seconds: auto_seconds,
                correct_seconds: auto_correct,
                precision: ratio(auto_correct, auto_seconds),
            },
            errors,
            latency,
            decisions,
        }
    }
}
