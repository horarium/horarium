//! App and site profiles: knowledge about applications as data (invariant I5).
//!
//! The crate is pure (`docs/architecture.md` §12): the caller reads the files
//! and passes their text to [`Catalog::load`]. The format is described in
//! `docs/adr/0009-catalog-profile-format.md` and `catalog/schema.json`.
//!
//! Titles and URLs are untrusted input (invariant I8). They are only ever
//! matched against patterns of the `regex` crate, which has no backtracking.

mod error;
mod examples;
mod exclusions;
mod extract;
mod load;
mod methods;
mod yaml;

pub use error::{FieldDiff, LoadError, MatchFailure};
pub use exclusions::Exclusions;
pub use extract::{Entity, Extraction, MAX_INPUT_BYTES, MAX_PATTERN_BYTES};
pub use load::{
    AppProfile, Catalog, Kind, MAX_ANCESTOR_LEVELS, MAX_BAND, Method, SiteProfile, Source,
};
pub use methods::{AppMethod, built_in_methods};
