//! Metrics (architecture §9 "Quality measurement") and the JSON report.

use serde::Serialize;

use crate::FewShotScope;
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
    /// Which step of the cascade decided; `None` without `--history-rules`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
}

/// The step of the cascade that gave an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Assigned from earlier days, without a request.
    History,
    /// Asked of the model.
    Model,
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
            source: None,
        }
    }

    /// An entity that earlier days always gave `project`: assigned with full
    /// confidence and without a request.
    #[must_use]
    pub fn from_history(date: &str, entity: &str, seconds: u64, gold: &str, project: &str) -> Self {
        let answer = Answer {
            project: project.into(),
            confidence: 1.0,
        };
        let mut decision = Self::new(date, entity, seconds, gold, Ok(answer), 0);
        decision.source = Some(Source::History);
        decision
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

/// The precision that auto-assignment must reach (roadmap Stage 0, check P2).
pub const TARGET_PRECISION: f64 = 0.95;
/// The sweep tries `0`, `1/STEPS`, ... `1`.
const SWEEP_STEPS: u32 = 20;

/// Auto-assignment at one threshold.
#[derive(Debug, Serialize)]
pub struct SweepPoint {
    pub threshold: f64,
    pub count: usize,
    pub seconds: u64,
    /// Of all time: how much `Assign confident` would take.
    pub coverage: Option<f64>,
    pub correct_seconds: u64,
    /// By time; `null` when nothing reached the threshold.
    pub precision: Option<f64>,
}

/// Auto-assignment precision against coverage over the thresholds.
#[derive(Debug, Serialize)]
pub struct ThresholdSweep {
    /// `false` when the model's confidence takes fewer than 2 distinct values
    /// (Qwen answers 0.95 every time): no threshold can tell its right answers
    /// from its wrong ones, so none is recommended.
    pub eligible: bool,
    pub target_precision: f64,
    /// The lowest threshold of the sweep with at least `target_precision`
    /// and some time assigned. `null` when the model is not eligible or no
    /// threshold reaches it.
    pub threshold_for_target: Option<f64>,
    pub points: Vec<SweepPoint>,
}

/// What the history step took and what it got right.
#[derive(Debug, Serialize)]
pub struct HistoryStep {
    /// The value of `--history-rules`.
    pub min_days: usize,
    pub count: usize,
    pub seconds: u64,
    /// Of all time.
    pub coverage: Option<f64>,
    pub correct_seconds: u64,
    /// By time; `null` when the step took nothing.
    pub precision: Option<f64>,
}

/// What the model saw, which is what the history step left.
#[derive(Debug, Serialize)]
pub struct ModelStep {
    pub count: usize,
    pub seconds: u64,
    /// Of all time.
    pub share: Option<f64>,
    pub correct_seconds: u64,
    /// Of all time, not of the model's: the part it adds to the cascade.
    pub time_correct_share: Option<f64>,
}

/// The cascade of `--history-rules`: the history step, then the model.
#[derive(Debug, Serialize)]
pub struct Cascade {
    pub history: HistoryStep,
    pub model: ModelStep,
    /// The time the two steps got right together, over all time. Equals
    /// `time_correct` of the report by construction; kept to show the sum.
    pub time_correct: TimeCorrect,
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
    /// For which requests the examples were sent (`--few-shot-scope`).
    pub few_shot_scope: FewShotScope,
    /// Only with `--history-rules`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cascade: Option<Cascade>,
    /// Number of evaluated groups, equal to `decisions.len()`. With
    /// `--history-rules` it includes groups the history step resolved without
    /// an HTTP request; `cascade.model.count` is the number of requests sent.
    pub requests: usize,
    pub time_correct: TimeCorrect,
    pub auto_assignments: AutoAssignments,
    pub threshold_sweep: ThresholdSweep,
    pub errors: Errors,
    pub latency: Latency,
    /// One entry per evaluated group, including history-step decisions, which
    /// carry no latency.
    pub decisions: Vec<Decision>,
}

/// What was measured; copied into the report.
pub struct Run<'a> {
    pub dataset: &'a str,
    pub endpoint: &'a str,
    pub model: &'a str,
    pub prompt_version: &'a str,
    pub few_shot: usize,
    pub few_shot_scope: FewShotScope,
    /// `--history-rules`, when given.
    pub history_min_days: Option<usize>,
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

        let auto = Assigned::at(&decisions, run.threshold);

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

        let cascade = run
            .history_min_days
            .map(|min_days| cascade(min_days, &decisions, total));

        Self {
            dataset: run.dataset.into(),
            endpoint: run.endpoint.into(),
            model: run.model.into(),
            prompt_version: run.prompt_version.into(),
            few_shot: run.few_shot,
            few_shot_scope: run.few_shot_scope,
            cascade,
            requests: decisions.len(),
            time_correct: TimeCorrect {
                total_seconds: total,
                correct_seconds: correct,
                share: ratio(correct, total).unwrap_or(0.0),
            },
            auto_assignments: AutoAssignments {
                threshold: run.threshold,
                count: auto.count,
                seconds: auto.seconds,
                correct_seconds: auto.correct_seconds,
                precision: ratio(auto.correct_seconds, auto.seconds),
            },
            threshold_sweep: sweep(&decisions, total),
            errors,
            latency,
            decisions,
        }
    }
}

/// What "Assign confident" would take at one threshold. `auto_assignments`
/// and every point of the sweep come from here, so the two cannot disagree.
struct Assigned {
    count: usize,
    seconds: u64,
    correct_seconds: u64,
}

impl Assigned {
    fn at(decisions: &[Decision], threshold: f64) -> Self {
        let auto = || {
            decisions
                .iter()
                .filter(move |d| d.is_auto_assignment(threshold))
        };
        Self {
            count: auto().count(),
            seconds: seconds(auto()),
            correct_seconds: seconds(auto().filter(|d| d.is_correct())),
        }
    }
}

#[allow(clippy::cast_precision_loss)] // At most SWEEP_STEPS.
fn sweep(decisions: &[Decision], total: u64) -> ThresholdSweep {
    let points: Vec<SweepPoint> = (0..=SWEEP_STEPS)
        .map(|step| {
            let threshold = f64::from(step) / f64::from(SWEEP_STEPS);
            let auto = Assigned::at(decisions, threshold);
            SweepPoint {
                threshold,
                count: auto.count,
                seconds: auto.seconds,
                coverage: ratio(auto.seconds, total),
                correct_seconds: auto.correct_seconds,
                precision: ratio(auto.correct_seconds, auto.seconds),
            }
        })
        .collect();

    // Only the model's confidence says anything: the history step always gives 1.
    let mut confidences: Vec<f64> = decisions
        .iter()
        .filter(|d| d.source != Some(Source::History))
        .filter_map(|d| d.confidence)
        .collect();
    confidences.sort_by(f64::total_cmp);
    confidences.dedup();
    let eligible = confidences.len() >= 2;

    let threshold_for_target = eligible
        .then(|| {
            points
                .iter()
                .find(|p| p.seconds > 0 && p.precision.is_some_and(|x| x >= TARGET_PRECISION))
                .map(|p| p.threshold)
        })
        .flatten();
    ThresholdSweep {
        eligible,
        target_precision: TARGET_PRECISION,
        threshold_for_target,
        points,
    }
}

fn cascade(min_days: usize, decisions: &[Decision], total: u64) -> Cascade {
    let step = |source| {
        decisions
            .iter()
            .filter(move |d| d.source == Some(source))
            .collect::<Vec<_>>()
    };
    let (history, model) = (step(Source::History), step(Source::Model));
    let (history_seconds, model_seconds) = (
        seconds(history.iter().copied()),
        seconds(model.iter().copied()),
    );
    let correct =
        |decisions: &[&Decision]| seconds(decisions.iter().copied().filter(|d| d.is_correct()));
    let (history_correct, model_correct) = (correct(&history), correct(&model));
    Cascade {
        history: HistoryStep {
            min_days,
            count: history.len(),
            seconds: history_seconds,
            coverage: ratio(history_seconds, total),
            correct_seconds: history_correct,
            precision: ratio(history_correct, history_seconds),
        },
        model: ModelStep {
            count: model.len(),
            seconds: model_seconds,
            share: ratio(model_seconds, total),
            correct_seconds: model_correct,
            time_correct_share: ratio(model_correct, total),
        },
        time_correct: TimeCorrect {
            total_seconds: total,
            correct_seconds: history_correct + model_correct,
            share: ratio(history_correct + model_correct, total).unwrap_or(0.0),
        },
    }
}
