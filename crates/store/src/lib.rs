//! Persistent storage for Horarium.
//!
//! This crate will hold the `SQLite` database access and its migrations. From
//! outside, only the `commands` crate may reach it (`docs/architecture.md` §12).
