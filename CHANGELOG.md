# Changelog

All notable user-visible changes to Horarium are recorded here. The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). [CONTRIBUTING.md](CONTRIBUTING.md#changelog) says which changes need an entry.

## [Unreleased]

### Added

- The `horarium` command line tool: `horarium status` says whether Horarium is recording and what is in front, `horarium today` lists today's active time by application and window title (`--json` for scripts), and `horarium doctor` checks the database, its permissions and the app's status. It only reads the database.
- The menu bar app records the day into `horarium.db` under `~/Library/Application Support/Horarium` and shows today's active total in its menu. Of a browser window only the application is recorded for now, because private windows cannot be told apart yet.

### Changed

- The database now always has its `-wal` and `-shm` files next to it, also after Horarium quits. Copy or back up all three files together: the command line tool refuses a database without them and asks to start the app once.

<!-- Entries go above this comment. Link references stay at the end of the file. -->

[Unreleased]: https://github.com/horarium/horarium/commits/main
