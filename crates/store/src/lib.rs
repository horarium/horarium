//! Persistent storage for Horarium: the `SQLite` database of raw spans.
//!
//! From outside, only the `commands` crate may reach this crate
//! (`docs/architecture.md` §12).
//!
//! [`Store`] owns the [`Coalescer`], so that three rules of ADR-0010 cannot be
//! broken by a caller:
//!
//! * released spans and the checkpoint of the unreleased tail are written in
//!   one transaction, so a crash cannot leave one without the other;
//! * a range deletion first finishes the running coalescer, so that nothing
//!   deleted comes back from memory;
//! * after a restart or a deletion, no new span starts before the latest
//!   stored one ends.
//!
//! Raw spans are append-only (I2). The only calls that change the database
//! after it is opened are [`Store::record`] and [`Store::finish`], which
//! append, and [`Store::delete_range`], the privacy action. The tail that is
//! not released yet is rewritten until it is.
//!
//! Window titles, document paths and URLs are untrusted input (I8). They are
//! only stored and read back, always as bound parameters.

mod error;
mod files;
mod migrate;
mod reader;
mod rows;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use horarium_collector_api::{
    Coalescer, CoalescerConfig, Input, MonotonicInstant, OpenSpan, RawSpan, Timeline,
};
use horarium_model::{Interval, UtcInstant};
use rusqlite::{Connection, FileControl, MAIN_DB, TransactionBehavior};

pub use error::StoreError;
pub use reader::{Reading, read};

/// The open database and the coalescer that feeds it.
///
/// One `Store` at a time can have a database open. Others read it with
/// [`read`].
///
/// Closing it leaves an empty `-wal` and a `-shm` file next to the database.
///
/// Dropping a `Store` without [`Store::finish`] loses what a crash would lose.
#[derive(Debug)]
pub struct Store {
    connection: Connection,
    path: PathBuf,
    config: CoalescerConfig,
    coalescer: Coalescer,
    /// Released spans not written yet. The coalescer returns a span only once,
    /// so it stays here until a transaction with it commits.
    pending: Vec<RawSpan>,
    /// Held for as long as the store is open.
    _lock: File,
}

impl Store {
    /// Opens the database at `path`, creating it and its directory if needed,
    /// readable by the owner only. An older schema is migrated, after a backup
    /// of the database next to it. A tail that an earlier run checkpointed and
    /// never released is released as stored.
    ///
    /// # Errors
    ///
    /// [`StoreError::InUse`] if the database is already open,
    /// [`StoreError::NewerSchema`] if a newer version of Horarium wrote it,
    /// [`StoreError::DamagedSchema`] if the schema version is negative, and
    /// otherwise what the file system or `SQLite` reports. Migrating an existing
    /// database needs a UTF-8 `path`, because `SQLite` takes the backup's path
    /// as text; a new database does not.
    pub fn open(path: impl AsRef<Path>, config: CoalescerConfig) -> Result<Self, StoreError> {
        let path = path.as_ref().to_path_buf();
        let lock = files::prepare(&path)?;
        let mut connection = Connection::open(&path)?;
        // `FULL` syncs every commit, so that a power loss costs no more than a
        // crash does. On macOS a plain sync leaves data in the drive's cache:
        // `fullfsync` flushes it for commits and `checkpoint_fullfsync` for
        // checkpoints, which copy the log into the database file and then
        // reuse the log. Elsewhere both do nothing.
        // `secure_delete` overwrites deleted rows with zeros, and temporary
        // data stays out of other files.
        connection.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA fullfsync = ON;
             PRAGMA checkpoint_fullfsync = ON;
             PRAGMA secure_delete = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA foreign_keys = ON;
             PRAGMA journal_size_limit = 0;",
        )?;
        // The log files stay after the last close, emptied, so that a reader
        // never has to create them (ADR-0015).
        let mut persist = 1;
        connection.file_control(Some(MAIN_DB), FileControl::PersistWal(&mut persist))?;
        migrate::migrate(&mut connection, &path, migrate::MIGRATIONS)?;
        connection.execute("UPDATE raw_span SET released = 1 WHERE released = 0", [])?;
        // A range deletion that a crash interrupted may have left deleted rows
        // in the write-ahead log.
        truncate_wal(&connection)?;
        let floor = rows::latest(&connection)?;
        Ok(Self {
            connection,
            path,
            config,
            coalescer: coalescer(config, floor),
            pending: Vec::new(),
            _lock: lock,
        })
    }

    /// Takes the next input: appends the spans it releases and checkpoints the
    /// whole unreleased tail.
    ///
    /// Every input is written, so a crash loses at most the time since the
    /// last one. While `Active`, a collector reports at least every 5 seconds,
    /// which is the limit of architecture §1. A locked or asleep stretch is
    /// different: its length is known only from the next input, so one that is
    /// still unfinished is lost in a crash.
    ///
    /// # Errors
    ///
    /// [`StoreError::TimeOutOfRange`] for an input that is at a time that cannot
    /// be stored, or whose spans would start or end at one; it is not taken. After any other error the input has been taken, and
    /// what it released is written by the next successful call.
    pub fn record(&mut self, input: Input) -> Result<(), StoreError> {
        let at = match &input {
            Input::Snapshot(snapshot) => snapshot.at.instant(),
            Input::Gap { at, .. } => at.instant(),
        };
        rows::nanoseconds(at).ok_or(StoreError::TimeOutOfRange)?;
        // The input is pushed into a copy, because the times of the spans it
        // settles and of the tail can lie outside what is stored although its
        // own time does not (a long idle time subtracted from an early one).
        // Keeping the copy only when all of them fit leaves the store as it
        // was for an input that is not taken.
        let mut next = self.coalescer.clone();
        let released = next.push(input);
        if !released
            .iter()
            .chain(&next.unreleased())
            .all(rows::storable)
        {
            return Err(StoreError::TimeOutOfRange);
        }
        self.coalescer = next;
        self.pending.extend(released);
        self.write()
    }

    /// Ends the current run and writes everything the coalescer still holds.
    /// Call it when recording stops. The store stays usable.
    ///
    /// # Errors
    ///
    /// What `SQLite` reports. Nothing is lost from memory: call again.
    pub fn finish(&mut self) -> Result<(), StoreError> {
        let released = self.coalescer.finish();
        self.pending.extend(released);
        self.write()
    }

    /// Deletes the time in `range`: the one privacy action that removes
    /// records (I2). Spans inside the range are removed, spans that cross one
    /// of its ends are cut there, and a span around the whole range is split.
    /// Time outside the range is not touched.
    ///
    /// The running coalescer is finished first, so the current run ends here.
    /// Pre-migration backups are deleted, because they may hold the deleted
    /// time. Inputs from inside the range that are still queued on the way to
    /// [`Store::record`] must be discarded by the caller.
    ///
    /// # Errors
    ///
    /// What the file system or `SQLite` reports. The deletion is then not known
    /// to be complete; call again.
    pub fn delete_range(&mut self, range: Interval) -> Result<(), StoreError> {
        if range.is_empty() {
            return Ok(());
        }
        self.finish()?;
        files::remove_backups(&self.path)?;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        rows::delete(&transaction, range)?;
        transaction.commit()?;
        // The records that pinned later runs may be the ones just deleted, so
        // the floor comes from what is left.
        let floor = rows::latest(&self.connection)?;
        self.coalescer = coalescer(self.config, floor);
        truncate_wal(&self.connection)
    }

    /// The released spans, in time order. A released row never changes (I2),
    /// but what a read shows of it can shrink: where timelines cover the same
    /// instant the higher one counts, and a span of a lower one is cut to the
    /// time no higher one covers (ADR-0016).
    ///
    /// # Errors
    ///
    /// What `SQLite` reports, or [`StoreError::Corrupt`] for a row that this
    /// version did not write. One such row fails the whole read, and the error
    /// names its `raw_span.id` and the column: the reads do not skip rows, so
    /// that no span is silently missing from what is shown.
    pub fn released_spans(&self) -> Result<Vec<RawSpan>, StoreError> {
        rows::read(&self.connection, true)
    }

    /// The checkpointed tail, in time order: spans that a later input can
    /// still change.
    ///
    /// # Errors
    ///
    /// As [`Store::released_spans`].
    pub fn unreleased_spans(&self) -> Result<Vec<RawSpan>, StoreError> {
        rows::read(&self.connection, false)
    }

    /// The spans that share time with `range`, released or not, in time
    /// order and not cut to it, resolved between timelines as
    /// [`Store::released_spans`] says. One query, so the two parts agree.
    ///
    /// # Errors
    ///
    /// As [`Store::released_spans`].
    pub fn spans_overlapping(&self, range: Interval) -> Result<Vec<RawSpan>, StoreError> {
        rows::overlapping(&self.connection, range)
    }

    /// The observation that still holds, from memory:
    /// [`Coalescer::open_span`].
    #[must_use]
    pub fn open_span(&self) -> Option<OpenSpan> {
        self.coalescer.open_span()
    }

    /// Where the timeline is at a reading of the clocks, from memory:
    /// [`Coalescer::timeline_at`].
    #[must_use]
    pub fn timeline_at(&self, wall: UtcInstant, mono: MonotonicInstant) -> UtcInstant {
        self.coalescer.timeline_at(wall, mono)
    }

    fn write(&mut self) -> Result<(), StoreError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // The tail is replaced whole: a later input can split and relabel it.
        transaction.execute("DELETE FROM raw_span WHERE released = 0", [])?;
        for span in &self.pending {
            rows::insert(&transaction, span, true)?;
        }
        for span in &self.coalescer.unreleased() {
            rows::insert(&transaction, span, false)?;
        }
        // An application seen only in a replaced tail has no spans left.
        rows::prune_apps(&transaction)?;
        transaction.commit()?;
        self.pending.clear();
        Ok(())
    }
}

fn coalescer(config: CoalescerConfig, floor: Option<(Timeline, UtcInstant)>) -> Coalescer {
    let coalescer = Coalescer::new(config);
    match floor {
        Some((timeline, end)) => coalescer.resume_after(timeline, end),
        None => coalescer,
    }
}

/// Moves the write-ahead log into the database and empties it.
fn truncate_wal(connection: &Connection) -> Result<(), StoreError> {
    connection.busy_timeout(Duration::from_secs(5))?;
    let busy: i64 =
        connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
    if busy != 0 {
        return Err(StoreError::Busy);
    }
    Ok(())
}
