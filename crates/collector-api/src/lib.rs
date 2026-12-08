//! The platform-independent side of activity collection.
//!
//! This crate will hold the snapshot type, the collector interface and the
//! replay of recorded event streams, so that everything downstream of the
//! collector builds and tests on Linux (`docs/architecture.md` §2, I6).
