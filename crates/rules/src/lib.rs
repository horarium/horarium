//! Rules: conditions over activities (`docs/architecture.md` §8 "Rule format").
//!
//! The crate is pure (`docs/architecture.md` §12): it does no I/O, and
//! [`Condition::matches`] is a pure function of the condition and the activity.
//! This first step covers the conditions over the L0 fields of an activity:
//! application, title, URL host and path, and document path.
//!
//! Titles, URLs and paths are untrusted input (invariant I8). They are only
//! compared or matched against patterns of the `regex` crate, which has no
//! backtracking, and a pattern never sees an input longer than
//! [`MAX_INPUT_BYTES`].

mod condition;

pub use condition::{Condition, ConditionError, MAX_DEPTH, MAX_LEAVES};
pub use horarium_catalog::MAX_INPUT_BYTES;
