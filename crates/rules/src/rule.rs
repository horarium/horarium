//! Rules and the decision of a rule set (`docs/architecture.md` §8
//! "Decision order", step 3; ADR-0023).

use std::collections::HashSet;
use std::fmt;

use horarium_activities::Activity;
use horarium_model::ProjectId;

use crate::{Condition, Specificity};

/// Identifier of a rule. Ids are ordered as text, which makes the headline
/// of a decision among equal rules the same for every order of the set.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RuleId(String);

impl RuleId {
    /// Wraps the text of an identifier, such as `r_0142`.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The identifier as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where a rule came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    /// Written by a person.
    Manual,
    /// Saved when a person confirmed an entity and project pair.
    Confirmation,
    /// Suggested by the model and then approved.
    Model,
    /// Written by an agent.
    Agent,
    /// Imported from a file.
    Import,
}

/// Who put a rule into effect. Every rule has one, because the model never
/// approves its own suggestion (invariant I3).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Approver {
    /// The person.
    User,
    /// An agent with the Write level, by client name.
    Agent(String),
}

impl fmt::Display for Approver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::User => f.write_str("user"),
            Self::Agent(client) => write!(f, "agent:{client}"),
        }
    }
}

/// Whether a rule takes part in decisions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RuleState {
    /// The rule decides.
    Enabled,
    /// The rule is kept and decides nothing.
    Disabled,
}

/// A condition that puts time on a project.
#[derive(Clone, Debug)]
pub struct Rule {
    /// Identifier, unique in a [`RuleSet`].
    pub id: RuleId,
    /// The project the rule assigns.
    pub project: ProjectId,
    /// What an activity must satisfy.
    pub condition: Condition,
    /// Where the rule came from.
    pub origin: Origin,
    /// Who approved it.
    pub approved_by: Approver,
    /// Enabled or disabled.
    pub state: RuleState,
}

/// Why a rule set could not be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuleSetError {
    /// Two rules have this id.
    DuplicateId(RuleId),
}

impl fmt::Display for RuleSetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateId(id) => write!(f, "two rules have the id {id}"),
        }
    }
}

impl std::error::Error for RuleSetError {}

/// Why a rule won: its id, origin and approver, with the rules of the same
/// rank and project that would have given the same answer.
#[derive(Clone, Debug)]
pub struct Explanation<'a> {
    /// The headline rule: the lowest id among the best-ranked matches.
    pub rule: &'a Rule,
    /// The other matching rules of the same rank and project, by id.
    pub also: Vec<&'a Rule>,
    /// The rank all of them share.
    pub specificity: Specificity,
}

impl Explanation<'_> {
    /// The project the winning rules assign.
    #[must_use]
    pub fn project(&self) -> ProjectId {
        self.rule.project
    }
}

/// The answer of [`RuleSet::decide`].
#[derive(Clone, Debug)]
pub enum RuleDecision<'a> {
    /// One project, with the rule that gives it.
    Winner(Explanation<'a>),
    /// The best-ranked matching rules name more than one project. The person
    /// decides; the rules are listed by id.
    Conflict(Vec<&'a Rule>),
    /// No enabled rule matches.
    NoMatch,
}

/// A set of rules with unique ids.
#[derive(Clone, Debug, Default)]
pub struct RuleSet {
    rules: Vec<Rule>,
}

impl RuleSet {
    /// Builds a set.
    ///
    /// # Errors
    ///
    /// [`RuleSetError::DuplicateId`] when two rules share an id.
    pub fn new(rules: Vec<Rule>) -> Result<Self, RuleSetError> {
        let mut seen = HashSet::new();
        for rule in &rules {
            if !seen.insert(&rule.id) {
                return Err(RuleSetError::DuplicateId(rule.id.clone()));
            }
        }
        Ok(Self { rules })
    }

    /// The rules, in the order they were given.
    #[must_use]
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// Decides one activity (ADR-0023).
    ///
    /// Disabled rules are ignored. Among the enabled rules that match, the
    /// highest [`Specificity`] decides: one project is a winner, several are
    /// a conflict. The answer does not depend on the order of the rules.
    #[must_use]
    pub fn decide(&self, activity: &Activity) -> RuleDecision<'_> {
        let mut best: Option<Specificity> = None;
        let mut top: Vec<&Rule> = Vec::new();
        for rule in &self.rules {
            if rule.state != RuleState::Enabled || !rule.condition.matches(activity) {
                continue;
            }
            let rank = rule.condition.specificity();
            match best {
                Some(current) if rank < current => {}
                Some(current) if rank == current => top.push(rule),
                _ => {
                    best = Some(rank);
                    top.clear();
                    top.push(rule);
                }
            }
        }
        let Some(specificity) = best else {
            return RuleDecision::NoMatch;
        };
        top.sort_by(|a, b| a.id.cmp(&b.id));
        let first = top[0];
        if top.iter().any(|rule| rule.project != first.project) {
            return RuleDecision::Conflict(top);
        }
        RuleDecision::Winner(Explanation {
            rule: first,
            also: top[1..].to_vec(),
            specificity,
        })
    }
}
