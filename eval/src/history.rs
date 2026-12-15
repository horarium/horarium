//! The history step of the cascade (architecture §9 "Cascade"), simulated from
//! the labeled dataset itself: an entity that earlier days always labeled with
//! the same project is assigned to it without asking the model.
//!
//! The `rules` crate does not exist yet, so this is a conservative stand-in, not
//! a rule engine. Like few-shot examples it treats every earlier day as
//! correctly labeled.

use std::collections::HashMap;

use crate::dataset::{Dataset, Day, NEW, NONE};

/// What the earlier days say about one entity.
struct Entry {
    /// The label of the first earlier day it appeared on.
    label: String,
    /// On how many earlier days it appeared.
    days: usize,
    /// Whether any earlier day gave it another label.
    mixed: bool,
}

/// The labels of the days seen so far.
#[derive(Default)]
pub struct Rules {
    entities: HashMap<String, Entry>,
}

impl Rules {
    /// Adds the labels of `day`. Call it only after `day` is scored, so that a
    /// day never creates a rule for itself or for an earlier day.
    ///
    /// Each group counts as one day for its entity, so `day` must hold an
    /// entity at most once, as [`Dataset::load`] checks.
    pub fn learn(&mut self, day: &Day) {
        for group in &day.groups {
            match self.entities.get_mut(&group.entity) {
                Some(entry) => {
                    entry.days += 1;
                    entry.mixed |= entry.label != group.gold;
                }
                None => {
                    self.entities.insert(
                        group.entity.clone(),
                        Entry {
                            label: group.gold.clone(),
                            days: 1,
                            mixed: false,
                        },
                    );
                }
            }
        }
    }

    /// Whether any earlier day labeled `entity`, with any label.
    #[must_use]
    pub fn has_seen(&self, entity: &str) -> bool {
        self.entities.contains_key(entity)
    }

    /// The project that every earlier day gave `entity`, when at least
    /// `min_days` earlier days did. `none` and `new` are no project, and an
    /// earlier day with another label, `none` and `new` included, leaves no
    /// rule: the step errs towards asking the model.
    ///
    /// A `min_days` of 0 acts as 1: an entity needs at least one earlier day.
    #[must_use]
    pub fn project(&self, entity: &str, min_days: usize) -> Option<&str> {
        let entry = self.entities.get(entity)?;
        (!entry.mixed && entry.days >= min_days.max(1) && entry.label != NONE && entry.label != NEW)
            .then_some(entry.label.as_str())
    }
}

/// How much of a dataset the history step takes, without any model.
#[derive(Debug, PartialEq, Eq)]
pub struct Coverage {
    pub requests: usize,
    pub history_requests: usize,
    pub seconds: u64,
    pub history_seconds: u64,
    pub history_correct_seconds: u64,
}

/// Replays the history step over `dataset`.
///
/// # Errors
///
/// Fails when the days are not in date order (see [`Dataset::check_order`]):
/// rules would then come from later days.
pub fn coverage(dataset: &Dataset, min_days: usize) -> Result<Coverage, String> {
    dataset.check_order()?;
    let mut rules = Rules::default();
    let mut total = Coverage {
        requests: 0,
        history_requests: 0,
        seconds: 0,
        history_seconds: 0,
        history_correct_seconds: 0,
    };
    for day in &dataset.days {
        for group in &day.groups {
            total.requests += 1;
            total.seconds += group.seconds();
            if let Some(project) = rules.project(&group.entity, min_days) {
                total.history_requests += 1;
                total.history_seconds += group.seconds();
                if project == group.gold {
                    total.history_correct_seconds += group.seconds();
                }
            }
        }
        rules.learn(day);
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::{Rules, coverage};
    use crate::dataset::{Activity, Dataset, Day, Group};

    fn day(date: &str, groups: &[(&str, &str)]) -> Day {
        Day {
            date: date.into(),
            groups: groups
                .iter()
                .map(|(entity, gold)| Group {
                    entity: (*entity).into(),
                    gold: (*gold).into(),
                    activities: vec![Activity {
                        app: "App".into(),
                        title: "t".into(),
                        url: None,
                        path: None,
                        seconds: 60,
                    }],
                })
                .collect(),
        }
    }

    fn rules(days: &[Day]) -> Rules {
        let mut rules = Rules::default();
        for day in days {
            rules.learn(day);
        }
        rules
    }

    #[test]
    fn needs_the_minimum_number_of_agreeing_days() {
        let rules = rules(&[day("d1", &[("e", "a")]), day("d2", &[("e", "a")])]);
        assert_eq!(rules.project("e", 1), Some("a"));
        assert_eq!(rules.project("e", 2), Some("a"));
        assert_eq!(rules.project("e", 3), None);
        assert_eq!(rules.project("unseen", 1), None);
    }

    #[test]
    fn has_seen_counts_any_label() {
        let rules = rules(&[day("d1", &[("a", "p"), ("n", "none"), ("w", "new")])]);
        for entity in ["a", "n", "w"] {
            assert!(rules.has_seen(entity), "{entity}");
        }
        assert!(!rules.has_seen("unseen"));
    }

    #[test]
    fn zero_days_acts_as_one() {
        let rules = rules(&[day("d1", &[("e", "a")])]);
        assert_eq!(rules.project("e", 0), Some("a"));
        assert_eq!(rules.project("unseen", 0), None);
    }

    #[test]
    fn none_and_new_create_no_rule() {
        let rules = rules(&[
            day("d1", &[("n", "none"), ("w", "new")]),
            day("d2", &[("n", "none"), ("w", "new")]),
        ]);
        assert_eq!(rules.project("n", 1), None);
        assert_eq!(rules.project("w", 1), None);
    }

    #[test]
    fn conflicting_labels_create_no_rule() {
        let rules = rules(&[
            day("d1", &[("ab", "a"), ("an", "a"), ("na", "none")]),
            day("d2", &[("ab", "b"), ("an", "none"), ("na", "a")]),
            day("d3", &[("ab", "b"), ("an", "a"), ("na", "a")]),
        ]);
        for entity in ["ab", "an", "na"] {
            assert_eq!(rules.project(entity, 1), None, "{entity}");
        }
    }

    #[test]
    fn a_day_not_learned_yet_creates_no_rule() {
        let mut rules = rules(&[day("d1", &[("e", "a")])]);
        let scored = day("d2", &[("e", "a")]);
        assert_eq!(rules.project("e", 2), None);
        rules.learn(&scored);
        assert_eq!(rules.project("e", 2), Some("a"));
    }

    #[test]
    fn coverage_rejects_days_out_of_order() {
        let dataset = Dataset {
            name: "misordered".into(),
            projects: Vec::new(),
            days: vec![
                day("2026-03-02", &[("e", "a")]),
                day("2026-03-01", &[("e", "a")]),
            ],
        };
        assert!(coverage(&dataset, 1).is_err());
    }
}
