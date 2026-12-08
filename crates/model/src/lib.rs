//! Domain types and time arithmetic for Horarium.
//!
//! This crate will hold the types shared by the rest of the workspace and the
//! arithmetic on time spans (midnight, daylight saving, overlaps). It is pure:
//! it does no I/O and depends on no other workspace crate
//! (`docs/architecture.md` §12).
