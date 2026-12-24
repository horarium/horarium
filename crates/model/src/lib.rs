//! Domain types and time arithmetic for Horarium.
//!
//! The crate is pure: it does no I/O and depends on no other workspace crate
//! (`docs/architecture.md` §12). Time zone rules come from a database compiled
//! into the binary, never from the files of the machine it runs on.
//!
//! The time rules are those of `docs/architecture.md` §7:
//!
//! * instants are UTC and carry the [`Zone`] in effect when they were recorded
//!   ([`Timestamp`]);
//! * the day of a record is its local date in that zone, so travelling later
//!   does not move past time to another day ([`Span::local_date`],
//!   [`Span::split_at_midnights`]);
//! * durations measured by a monotonic clock are kept as measured
//!   ([`Span::from_duration`]).
//!
//! All ranges are half-open, `[start, end)`.

mod entity;
mod interval;
mod project;
mod span;
mod zone;

pub use entity::{EntityKey, EntityKeyError, MAX_ID_BYTES, MAX_KIND_BYTES, MAX_SOURCE_BYTES};
pub use interval::{EndBeforeStart, Interval, union};
/// A UTC instant. This is [`jiff::Timestamp`] itself, re-exported on purpose:
/// the jiff instant and civil date types are part of this crate's public
/// contract, so the other crates share one time library and convert nothing.
/// Changing it means changing every crate that uses these types.
pub use jiff::Timestamp as UtcInstant;
/// A calendar date without a zone: [`jiff::civil::Date`], re-exported on
/// purpose for the same reason as [`UtcInstant`].
pub use jiff::civil::Date;
pub use project::{Color, ColorError, Project, ProjectId, ProjectTree, TreeError};
pub use span::{Span, SpanError};
pub use zone::{Timestamp, Zone, ZoneError};
