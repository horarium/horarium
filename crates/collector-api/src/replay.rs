//! The replay format, version 3: `docs/formats/replay.md`.

use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::Duration;

use horarium_model::{Timestamp, UtcInstant, Zone};
use serde::Deserialize;
use url::Url;

use crate::{
    AppRef, Collector, CollectorError, Input, Moment, MonotonicInstant, Permission,
    PermissionReport, PrivateUnknownBrowser, ReportedState, Signals, Snapshot, SnapshotSink,
};

/// The `format` field of the first line of a replay file.
pub const REPLAY_FORMAT: &str = "horarium-replay";
/// The major version this reader understands.
pub const REPLAY_VERSION: u64 = 3;

/// A collector that delivers a recorded stream.
///
/// The whole recording is held in memory: a recording with an invalid line
/// delivers nothing, so every line is read and checked before the first
/// input is delivered. Replay is for tests and fixtures, which are small; it
/// is not meant for recordings of unbounded size.
#[derive(Clone, Debug)]
pub struct ReplayCollector {
    inputs: Vec<Input>,
    private_unknown: Vec<PrivateUnknownBrowser>,
}

impl ReplayCollector {
    /// Reads the whole recording from a file.
    ///
    /// # Errors
    ///
    /// [`ReplayError`] if the file cannot be read or is not a valid recording
    /// of a supported version.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ReplayError> {
        Self::from_reader(BufReader::new(File::open(path)?))
    }

    /// Reads the whole recording. Nothing is delivered from a recording that
    /// has an invalid line.
    ///
    /// # Errors
    ///
    /// As [`ReplayCollector::open`].
    pub fn from_reader(reader: impl BufRead) -> Result<Self, ReplayError> {
        let mut lines = reader.lines();
        let header = lines.next().ok_or(ReplayError::MissingHeader)?;
        check_header(&read_line(header, 1)?)?;

        let mut inputs = Vec::new();
        for (index, line) in lines.enumerate() {
            let number = index + 2;
            let invalid = |reason: String| ReplayError::Line { number, reason };
            let record: Record = serde_json::from_str(&read_line(line, number)?)
                .map_err(|error| invalid(error.to_string()))?;
            inputs.push(record.into_input().map_err(invalid)?);
        }
        Ok(Self {
            inputs,
            private_unknown: Vec::new(),
        })
    }

    /// Makes the permission report list `browsers`, as a collector on a
    /// computer with those browsers would. The recording format carries no
    /// permissions, so a test says them here.
    #[must_use]
    pub fn with_private_unknown(mut self, browsers: Vec<PrivateUnknownBrowser>) -> Self {
        self.private_unknown = browsers;
        self
    }

    /// The recorded inputs, in file order.
    #[must_use]
    pub fn inputs(&self) -> &[Input] {
        &self.inputs
    }
}

impl Collector for ReplayCollector {
    /// Delivers every recorded input before returning. Each subscription gets
    /// the recording from the start.
    fn subscribe(&mut self, mut sink: SnapshotSink) -> Result<(), CollectorError> {
        for input in &self.inputs {
            sink(input.clone());
        }
        Ok(())
    }

    fn permissions(&self) -> PermissionReport {
        PermissionReport {
            accessibility: Permission::NotRequired,
            automation: Vec::new(),
            private_unknown: self.private_unknown.clone(),
        }
    }

    /// The clocks stand where the recording ended: the time of its last input.
    /// `None` for an empty recording.
    fn moment(&self) -> Option<Moment> {
        Some(match self.inputs.last()? {
            Input::Snapshot(snapshot) => Moment {
                at: snapshot.at.clone(),
                mono: snapshot.mono,
                idle_for: snapshot.idle_for,
            },
            Input::Gap { at, mono, idle_for } => Moment {
                at: at.clone(),
                mono: *mono,
                idle_for: *idle_for,
            },
        })
    }
}

/// A line that is not UTF-8 is an invalid line and keeps its number; any other
/// read failure is [`ReplayError::Io`].
fn read_line(line: io::Result<String>, number: usize) -> Result<String, ReplayError> {
    line.map_err(|error| match error.kind() {
        io::ErrorKind::InvalidData => ReplayError::Line {
            number,
            reason: format!("not UTF-8: {error}"),
        },
        _ => ReplayError::Io(error),
    })
}

/// Only `format` and `version` are fixed for every version, so they are checked
/// before anything else about the header.
fn check_header(line: &str) -> Result<(), ReplayError> {
    #[derive(Deserialize)]
    struct Version {
        format: String,
        version: serde_json::Value,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct HeaderV3 {
        #[serde(rename = "format")]
        _format: String,
        #[serde(rename = "version")]
        _version: u64,
    }

    let header: Version = serde_json::from_str(line).map_err(|_| ReplayError::MissingHeader)?;
    if header.format != REPLAY_FORMAT {
        return Err(ReplayError::MissingHeader);
    }
    if header.version.as_u64() != Some(REPLAY_VERSION) {
        return Err(ReplayError::UnsupportedVersion(header.version.to_string()));
    }
    serde_json::from_str::<HeaderV3>(line).map_err(|error| ReplayError::Line {
        number: 1,
        reason: error.to_string(),
    })?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Record {
    Snapshot {
        at: String,
        zone: Option<String>,
        offset_seconds: Option<i32>,
        mono_ms: u64,
        idle_ms: u64,
        state: State,
        app: App,
        window_title: Option<String>,
        document: Option<PathBuf>,
        url: Option<String>,
        method_field: Option<String>,
        #[serde(default)]
        signals: SignalsRecord,
        #[serde(default)]
        private: bool,
    },
    Gap {
        at: String,
        zone: Option<String>,
        offset_seconds: Option<i32>,
        mono_ms: u64,
        idle_ms: u64,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Active,
    Locked,
    Asleep,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct App {
    bundle_id: String,
    name: String,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SignalsRecord {
    call: bool,
    fullscreen_video: bool,
}

impl Record {
    fn into_input(self) -> Result<Input, String> {
        match self {
            Self::Snapshot {
                at,
                zone,
                offset_seconds,
                mono_ms,
                idle_ms,
                state,
                app,
                window_title,
                document,
                url,
                method_field,
                signals,
                private,
            } => Ok(Input::from(Snapshot {
                at: timestamp(&at, zone.as_deref(), offset_seconds)?,
                mono: monotonic(mono_ms),
                idle_for: Duration::from_millis(idle_ms),
                app: AppRef {
                    bundle_id: app.bundle_id,
                    name: app.name,
                },
                window_title,
                document,
                url: url
                    .map(|text| Url::parse(&text))
                    .transpose()
                    .map_err(|error| format!("invalid url: {error}"))?,
                method_field,
                state: match state {
                    State::Active => ReportedState::Active,
                    State::Locked => ReportedState::Locked,
                    State::Asleep => ReportedState::Asleep,
                },
                signals: Signals {
                    call: signals.call,
                    fullscreen_video: signals.fullscreen_video,
                },
                private,
            })),
            Self::Gap {
                at,
                zone,
                offset_seconds,
                mono_ms,
                idle_ms,
            } => Ok(Input::Gap {
                at: timestamp(&at, zone.as_deref(), offset_seconds)?,
                mono: monotonic(mono_ms),
                idle_for: Duration::from_millis(idle_ms),
            }),
        }
    }
}

fn monotonic(milliseconds: u64) -> MonotonicInstant {
    MonotonicInstant::new(Duration::from_millis(milliseconds))
}

fn timestamp(at: &str, zone: Option<&str>, offset: Option<i32>) -> Result<Timestamp, String> {
    // The instant parser also takes numeric offsets; the format does not.
    if !at.ends_with('Z') {
        return Err("`at` must be a UTC time ending in `Z`".to_owned());
    }
    let instant: UtcInstant = at
        .parse()
        .map_err(|error| format!("invalid `at`: {error}"))?;
    let zone = match (zone, offset) {
        (Some(name), None) => Zone::iana(name),
        (None, Some(seconds)) => Zone::fixed(seconds),
        _ => return Err("exactly one of `zone` and `offset_seconds` is required".to_owned()),
    }
    .map_err(|error| error.to_string())?;
    Ok(Timestamp::new(instant, zone))
}

/// Why a recording could not be read.
#[derive(Debug)]
pub enum ReplayError {
    /// Reading failed.
    Io(io::Error),
    /// The first line is not the header of a replay file.
    MissingHeader,
    /// The recording has a major version this reader does not understand.
    UnsupportedVersion(String),
    /// A line is invalid, including a line that is not UTF-8.
    Line {
        /// The line, counted from 1.
        number: usize,
        /// What is wrong with it.
        reason: String,
    },
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "cannot read the recording: {error}"),
            Self::MissingHeader => write!(
                f,
                "not a replay file: the first line must be a `{REPLAY_FORMAT}` header"
            ),
            Self::UnsupportedVersion(found) => write!(
                f,
                "unsupported replay format version {found}: this reader supports version {REPLAY_VERSION}"
            ),
            Self::Line { number, reason } => write!(f, "line {number}: {reason}"),
        }
    }
}

impl Error for ReplayError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for ReplayError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}
