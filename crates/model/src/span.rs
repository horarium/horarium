use std::error::Error;
use std::fmt;
use std::time::Duration;

use jiff::SignedDuration;

use crate::{Date, EndBeforeStart, Interval, Timestamp, UtcInstant, Zone};

/// A recorded half-open stretch of time, `[start, end)`, in one recording zone.
///
/// A span keeps the zone in effect at its start for its whole length, so it
/// is always read on the clock it was recorded with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    interval: Interval,
    zone: Zone,
}

impl Span {
    /// The span from `start` up to `end`, recorded in the zone of `start`.
    ///
    /// # Errors
    ///
    /// [`EndBeforeStart`] if `end` is earlier than `start`.
    pub fn new(start: Timestamp, end: UtcInstant) -> Result<Self, EndBeforeStart> {
        let (start, zone) = start.into_parts();
        Ok(Self {
            interval: Interval::new(start, end)?,
            zone,
        })
    }

    /// The span starting at `start` and lasting `duration`.
    ///
    /// This is the constructor for measured time: take `duration` from a
    /// monotonic clock, and a jump of the system clock while recording does
    /// not distort it. The end is derived from the start, not read from the
    /// system clock.
    ///
    /// # Errors
    ///
    /// [`SpanError::OutOfRange`] if the end cannot be represented.
    pub fn from_duration(start: Timestamp, duration: Duration) -> Result<Self, SpanError> {
        let end = SignedDuration::try_from(duration)
            .ok()
            .and_then(|d| start.instant().checked_add(d).ok())
            .ok_or(SpanError::OutOfRange)?;
        // Defensive and never taken: `duration` is not negative, so `end` is
        // never before `start` and `new` cannot fail here.
        Self::new(start, end).map_err(|_| SpanError::OutOfRange)
    }

    /// The start, with the recording zone.
    #[must_use]
    pub fn start(&self) -> Timestamp {
        Timestamp::new(self.interval.start(), self.zone.clone())
    }

    /// The first instant after the span.
    #[must_use]
    pub fn end(&self) -> UtcInstant {
        self.interval.end()
    }

    /// The zone the span was recorded in.
    #[must_use]
    pub fn zone(&self) -> &Zone {
        &self.zone
    }

    /// The UTC range of the span, for set operations such as
    /// [`union`](crate::union).
    #[must_use]
    pub fn interval(&self) -> Interval {
        self.interval
    }

    /// Elapsed time from start to end. It is not the difference between the
    /// two local clock readings, which a daylight saving change would skew.
    #[must_use]
    pub fn duration(&self) -> Duration {
        self.interval.duration()
    }

    /// The time common to both spans, or `None` if they share none. The result
    /// does not depend on the order of the spans, and so carries no zone; use
    /// [`Span::clip`] to keep one.
    #[must_use]
    pub fn intersection(&self, other: &Self) -> Option<Interval> {
        self.interval.intersection(&other.interval)
    }

    /// The part of this span inside `range`, still in this span's zone, or
    /// `None` if no time is inside.
    #[must_use]
    pub fn clip(&self, range: &Interval) -> Option<Self> {
        self.interval.intersection(range).map(|interval| Self {
            interval,
            zone: self.zone.clone(),
        })
    }

    /// The date of the span's start in its recording zone.
    ///
    /// A span may cross midnight. To attribute time to days, take the date of
    /// each piece of [`Span::split_at_midnights`].
    #[must_use]
    pub fn local_date(&self) -> Date {
        self.zone.local_date(self.interval.start())
    }

    /// Cuts the span wherever the date changes in its recording zone.
    ///
    /// The pieces are in time order, each begins where the previous one ends,
    /// together they cover exactly this span, and each lies on one local date.
    /// A span within one day, including an empty one, comes back whole.
    ///
    /// Where a zone's clock is set back across midnight, a date occurs in two
    /// separate stretches, so two pieces can carry the same date.
    #[must_use]
    pub fn split_at_midnights(&self) -> Vec<Self> {
        let end = self.interval.end();
        let mut pieces = Vec::new();
        let mut rest = self.clone();
        while let Some(cut) = self.zone.next_date_change(rest.interval.start(), end) {
            let (Ok(head), Ok(tail)) = (
                Interval::new(rest.interval.start(), cut),
                Interval::new(cut, end),
            ) else {
                // A cut lies strictly between the start and `end`, so this
                // branch is unreachable. Fail loudly in tests; in a release
                // build keep the rest whole rather than lose time.
                debug_assert!(false, "date change {cut} outside the span");
                break;
            };
            pieces.push(Self {
                interval: head,
                zone: self.zone.clone(),
            });
            rest.interval = tail;
        }
        pieces.push(rest);
        pieces
    }
}

/// Why a [`Span`] could not be built from a duration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanError {
    /// The end of the span is beyond the supported range of time.
    OutOfRange,
}

impl fmt::Display for SpanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfRange => f.write_str("the end of the span is out of range"),
        }
    }
}

impl Error for SpanError {}
