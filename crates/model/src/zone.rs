use std::error::Error;
use std::fmt;

use jiff::tz::{Offset, TimeZone, TimeZoneDatabase};

use crate::{Date, UtcInstant};

/// The time zone in effect when something was recorded: an IANA zone such as
/// `Europe/Madrid`, or a fixed offset from UTC when no zone name is known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    rules: TimeZone,
    /// Whether the zone was looked up by name. The rules alone cannot tell:
    /// jiff reports a zero fixed offset as the zone `UTC`.
    named: bool,
}

impl Zone {
    /// Looks up an IANA zone in the bundled time zone database.
    ///
    /// # Errors
    ///
    /// [`ZoneError::UnknownName`] if the database has no zone of that name.
    /// The empty name and `Etc/Unknown`, which jiff keeps as a placeholder
    /// for an unknown zone, are rejected the same way.
    pub fn iana(name: &str) -> Result<Self, ZoneError> {
        match TimeZoneDatabase::bundled().get(name) {
            Ok(rules) if !rules.is_unknown() => Ok(Self { rules, named: true }),
            _ => Err(ZoneError::UnknownName(name.to_owned())),
        }
    }

    /// A fixed offset, in seconds east of UTC.
    ///
    /// # Errors
    ///
    /// [`ZoneError::OffsetOutOfRange`] if the offset is 26 hours or more.
    pub fn fixed(seconds_east: i32) -> Result<Self, ZoneError> {
        Offset::from_seconds(seconds_east)
            .map(|offset| Self {
                rules: TimeZone::fixed(offset),
                named: false,
            })
            .map_err(|_| ZoneError::OffsetOutOfRange(seconds_east))
    }

    /// The IANA name, or `None` for a fixed offset.
    #[must_use]
    pub fn iana_name(&self) -> Option<&str> {
        self.rules.iana_name().filter(|_| self.named)
    }

    /// The offset from UTC in effect in this zone at `instant`, in seconds
    /// east of UTC.
    #[must_use]
    pub fn offset_seconds_at(&self, instant: UtcInstant) -> i32 {
        self.rules.to_offset(instant).seconds()
    }

    /// The calendar date shown by a clock in this zone at `instant`.
    #[must_use]
    pub fn local_date(&self, instant: UtcInstant) -> Date {
        self.rules.to_datetime(instant).date()
    }

    /// The first instant after `after` and before `before` at which the local
    /// date differs from the date at `after`.
    ///
    /// This is normally local midnight. It follows the clock through offset
    /// transitions: a skipped midnight makes the day start at the transition,
    /// a skipped day is passed over, and a clock set back across midnight
    /// changes the date once per crossing.
    pub(crate) fn next_date_change(
        &self,
        after: UtcInstant,
        before: UtcInstant,
    ) -> Option<UtcInstant> {
        let date = self.local_date(after);
        let next_midnight = date.tomorrow().ok().map(|day| day.at(0, 0, 0, 0));
        let mut transitions = self.rules.following(after);
        // `cursor` starts a stretch of constant offset on which the date is
        // still `date`.
        let mut cursor = after;
        loop {
            let transition = transitions.next().map(|t| t.timestamp());
            let midnight = next_midnight
                .and_then(|local| self.rules.to_offset(cursor).to_timestamp(local).ok());
            let boundary = match (midnight, transition) {
                (Some(midnight), Some(transition)) if midnight < transition => midnight,
                (_, Some(transition)) => {
                    // Midnight at this offset, if any, is not earlier than
                    // the transition.
                    if transition >= before {
                        return None;
                    }
                    if self.local_date(transition) == date {
                        cursor = transition;
                        continue;
                    }
                    transition
                }
                (midnight, None) => midnight?,
            };
            return (boundary < before).then_some(boundary);
        }
    }
}

/// Why a [`Zone`] could not be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZoneError {
    /// The time zone database has no zone of this name.
    UnknownName(String),
    /// The offset, in seconds, is outside the supported range.
    OffsetOutOfRange(i32),
}

impl fmt::Display for ZoneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownName(name) => write!(f, "unknown time zone name: {name:?}"),
            Self::OffsetOutOfRange(seconds) => {
                write!(f, "UTC offset out of range: {seconds} seconds")
            }
        }
    }
}

impl Error for ZoneError {}

/// A UTC instant together with the zone in effect when it was recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timestamp {
    instant: UtcInstant,
    zone: Zone,
}

impl Timestamp {
    /// An instant recorded in `zone`.
    #[must_use]
    pub fn new(instant: UtcInstant, zone: Zone) -> Self {
        Self { instant, zone }
    }

    pub(crate) fn into_parts(self) -> (UtcInstant, Zone) {
        (self.instant, self.zone)
    }

    /// The UTC instant.
    #[must_use]
    pub fn instant(&self) -> UtcInstant {
        self.instant
    }

    /// The zone in effect at the time of recording.
    #[must_use]
    pub fn zone(&self) -> &Zone {
        &self.zone
    }

    /// The date on the local clock at the time of recording.
    #[must_use]
    pub fn local_date(&self) -> Date {
        self.zone.local_date(self.instant)
    }
}
