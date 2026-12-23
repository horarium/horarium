//! Numbered one-way schema migrations. The number of the schema is kept in
//! `PRAGMA user_version`.

use std::fs;
use std::io;
use std::path::Path;

use rusqlite::{Connection, TransactionBehavior};

use crate::{StoreError, files};

/// Migration `n` (counted from 1) takes the schema from version `n - 1` to
/// `n`. A released migration is never edited; add a new one.
///
/// Times are nanoseconds since the Unix epoch, in UTC. A span has either an
/// IANA zone name or a fixed offset. `Locked` and `Asleep` spans have no
/// content columns at all.
pub(crate) const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE app (
        id        INTEGER PRIMARY KEY,
        bundle_id TEXT NOT NULL,
        name      TEXT NOT NULL,
        profile   TEXT,
        UNIQUE (bundle_id, name)
    ) STRICT;

    CREATE TABLE raw_span (
        id               INTEGER PRIMARY KEY,
        source           TEXT    NOT NULL,
        start_ns         INTEGER NOT NULL,
        end_ns           INTEGER NOT NULL,
        zone_name        TEXT,
        offset_seconds   INTEGER,
        state            TEXT    NOT NULL
                         CHECK (state IN ('active', 'idle', 'locked', 'asleep')),
        app_id           INTEGER REFERENCES app (id),
        title            TEXT,
        url              TEXT,
        path             BLOB,
        call             INTEGER CHECK (call IN (0, 1)),
        fullscreen_video INTEGER CHECK (fullscreen_video IN (0, 1)),
        released         INTEGER NOT NULL CHECK (released IN (0, 1)),
        CHECK (end_ns > start_ns),
        CHECK ((zone_name IS NULL) <> (offset_seconds IS NULL)),
        CHECK ((app_id IS NULL) = (state IN ('locked', 'asleep'))),
        CHECK ((app_id IS NULL) = (call IS NULL)),
        CHECK ((app_id IS NULL) = (fullscreen_video IS NULL)),
        CHECK (app_id IS NOT NULL OR (title IS NULL AND url IS NULL AND path IS NULL))
    ) STRICT;

    CREATE UNIQUE INDEX raw_span_start ON raw_span (source, start_ns);
    CREATE INDEX raw_span_end ON raw_span (end_ns);
    CREATE INDEX raw_span_app ON raw_span (app_id);
    CREATE INDEX raw_span_unreleased ON raw_span (released) WHERE released = 0;
",
    "
    -- ADR-0016: a timeline is a stretch of recorded time whose spans do not
    -- overlap. Every row written before it belongs to timeline 0.
    ALTER TABLE raw_span ADD COLUMN timeline INTEGER NOT NULL DEFAULT 0
        CHECK (timeline >= 0 AND timeline <= 4294967295);
    DROP INDEX raw_span_start;
    CREATE UNIQUE INDEX raw_span_start ON raw_span (source, timeline, start_ns);
    -- Reads ask for the lowest and highest timeline on every call.
    CREATE INDEX raw_span_timeline ON raw_span (timeline);
",
    "
    -- ADR-0019: the value an extraction method read from the window.
    ALTER TABLE raw_span ADD COLUMN method_field TEXT
        CHECK (method_field IS NULL OR app_id IS NOT NULL);
",
];

/// Brings the database to the last version of `migrations`. A database that
/// already has a schema is copied before the first change.
pub(crate) fn migrate(
    connection: &mut Connection,
    path: &Path,
    migrations: &[&str],
) -> Result<(), StoreError> {
    let found: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let supported = i64::try_from(migrations.len()).unwrap_or(i64::MAX);
    let newer = StoreError::NewerSchema { found, supported };
    // A negative version does not fit in `usize` and is damage, not a schema
    // this build is too old to read. A positive value that does not fit is
    // still newer than anything this build knows.
    let Ok(done) = usize::try_from(found) else {
        return Err(if found < 0 {
            StoreError::DamagedSchema { found }
        } else {
            newer
        });
    };
    let Some(missing) = migrations.get(done..) else {
        return Err(newer);
    };
    if missing.is_empty() {
        return Ok(());
    }
    if found > 0 {
        backup(connection, path, found)?;
    }
    for (version, sql) in (found + 1..).zip(missing) {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute_batch(sql)?;
        transaction.pragma_update(None, "user_version", version)?;
        transaction.commit()?;
    }
    Ok(())
}

fn backup(connection: &Connection, path: &Path, version: i64) -> Result<(), StoreError> {
    let target = files::backup_path(path, version);
    // Left over from a migration that failed or was interrupted.
    match fs::remove_file(&target) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    // `VACUUM INTO` accepts an empty file, which is how the copy gets the
    // owner-only mode from the start.
    files::open_private(&target)?;
    let name = target.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the database path is not UTF-8",
        )
    })?;
    connection.execute("VACUUM INTO ?1", [name])?;
    files::open_private(&target)?.sync_all()?;
    // The new directory entry must survive a power loss too, or the backup
    // can vanish while the migrated schema stays. Opening a directory as a
    // file works on Unix only; Horarium runs on macOS and is tested on Linux.
    #[cfg(unix)]
    {
        let dir = target
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(connection: &Connection) -> i64 {
        connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("version")
    }

    fn latest() -> i64 {
        i64::try_from(MIGRATIONS.len()).expect("a few migrations")
    }

    #[test]
    fn an_empty_database_migrates_once_without_a_backup() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("db");
        let mut connection = Connection::open(&path).expect("open");

        migrate(&mut connection, &path, MIGRATIONS).expect("first run");
        assert_eq!(version(&connection), latest());
        let schema = |connection: &Connection| -> String {
            connection
                .query_row(
                    "SELECT group_concat(sql, ';') FROM sqlite_schema ORDER BY name",
                    [],
                    |row| row.get(0),
                )
                .expect("schema")
        };
        let first = schema(&connection);

        migrate(&mut connection, &path, MIGRATIONS).expect("second run");
        assert_eq!(version(&connection), latest());
        assert_eq!(schema(&connection), first);
        assert!(!files::backup_path(&path, latest()).exists());
    }

    #[test]
    fn a_backup_holds_the_database_as_it_was_before_migrating() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("db");
        let mut connection = Connection::open(&path).expect("open");
        let old = ["CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (7);"];
        migrate(&mut connection, &path, &old).expect("old schema");

        let new = [old[0], "DELETE FROM t;"];
        migrate(&mut connection, &path, &new).expect("migrate");
        assert_eq!(version(&connection), 2);

        let backup = files::backup_path(&path, 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&backup).expect("backup").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let copy = Connection::open(&backup).expect("open the backup");
        assert_eq!(version(&copy), 1);
        let x: i64 = copy
            .query_row("SELECT x FROM t", [], |row| row.get(0))
            .expect("row");
        assert_eq!(x, 7);

        // Names that only start like a backup are someone else's files.
        let others = ["db.backup-v", "db.backup-v1-notes", "db.backup-vstuff"]
            .map(|name| directory.path().join(name));
        for other in &others {
            fs::write(other, "keep").expect("other file");
        }
        files::remove_backups(&path).expect("remove");
        assert!(!backup.exists());
        assert!(path.exists());
        for other in &others {
            assert!(other.exists(), "{} was removed", other.display());
        }
    }

    #[test]
    fn rows_written_before_timelines_belong_to_timeline_zero() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("db");
        let mut connection = Connection::open(&path).expect("open");
        migrate(&mut connection, &path, &MIGRATIONS[..1]).expect("first schema");
        connection
            .execute(
                "INSERT INTO raw_span (source, start_ns, end_ns, zone_name, state, released)
                 VALUES ('collector', 1, 2, 'UTC', 'locked', 1)",
                [],
            )
            .expect("an old row");

        migrate(&mut connection, &path, MIGRATIONS).expect("migrate");
        let timeline: i64 = connection
            .query_row("SELECT timeline FROM raw_span", [], |row| row.get(0))
            .expect("row");
        assert_eq!(timeline, 0);
        // The same start in another timeline is allowed, in the same one not.
        let insert = |timeline: i64| {
            connection.execute(
                "INSERT INTO raw_span (source, start_ns, end_ns, zone_name, state, released, timeline)
                 VALUES ('collector', 1, 2, 'UTC', 'locked', 1, ?1)",
                [timeline],
            )
        };
        assert!(insert(1).is_ok());
        assert!(insert(1).is_err());
        assert!(insert(-1).is_err());
    }

    #[test]
    fn a_failed_migration_changes_nothing_and_can_be_retried() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let path = directory.path().join("db");
        let mut connection = Connection::open(&path).expect("open");
        let old = "CREATE TABLE t (x INTEGER);";
        migrate(&mut connection, &path, &[old]).expect("old schema");

        let broken = [old, "CREATE TABLE u (x INTEGER); no such statement;"];
        assert!(migrate(&mut connection, &path, &broken).is_err());
        assert_eq!(version(&connection), 1);

        let fixed = [old, "CREATE TABLE u (x INTEGER);"];
        migrate(&mut connection, &path, &fixed).expect("retry");
        assert_eq!(version(&connection), 2);
    }
}
