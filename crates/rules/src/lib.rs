//! Rules: conditions over activities (`docs/architecture.md` §8 "Rule format").
//!
//! A [`RuleSet`] decides one activity by specificity, with conflicts shown
//! and not resolved (`docs/adr/0023-rule-specificity.md`).
//!
//! The crate is pure (`docs/architecture.md` §12): it does no I/O, and
//! [`Condition::matches`] is a pure function of the condition and the activity.
//! Conditions cover the L0 fields of an activity (application, title, URL host
//! and path, document path) and the catalog data on it: app profile and
//! family, site host, entity key and kind, and catalog fields.
//!
//! Titles, URLs, paths and catalog fields are untrusted input (invariant I8).
//! They are only compared or matched against patterns of the `regex` crate,
//! which has no backtracking, and a pattern never sees an input longer than
//! [`MAX_INPUT_BYTES`].

mod condition;
mod rule;

pub use condition::{Condition, ConditionError, MAX_DEPTH, MAX_LEAVES, Specificity};
pub use horarium_catalog::MAX_INPUT_BYTES;
pub use rule::{
    Approver, Explanation, Origin, Rule, RuleDecision, RuleId, RuleSet, RuleSetError, RuleState,
};
