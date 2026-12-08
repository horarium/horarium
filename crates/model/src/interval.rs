use std::error::Error;
use std::fmt;
use std::time::Duration;

use crate::UtcInstant;

/// A half-open range of UTC time, `[start, end)`, with `start <= end`.
///
/// It carries no zone: it is what set operations on time work with. A recorded
/// stretch of time is a [`Span`](crate::Span).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Interval {
    start: UtcInstant,
    end: UtcInstant,
}

impl Interval {
    /// The range from `start` up to, but not including, `end`.
    ///
    /// # Errors
    ///
    /// [`EndBeforeStart`] if `end` is earlier than `start`.
    pub fn new(start: UtcInstant, end: UtcInstant) -> Result<Self, EndBeforeStart> {
        if end < start {
            return Err(EndBeforeStart { start, end });
        }
        Ok(Self { start, end })
    }

    /// The first instant of the range.
    #[must_use]
    pub fn start(&self) -> UtcInstant {
        self.start
    }

    /// The first instant after the range.
    #[must_use]
    pub fn end(&self) -> UtcInstant {
        self.end
    }

    /// Whether the range contains no time.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    /// Elapsed time from start to end.
    #[must_use]
    pub fn duration(&self) -> Duration {
        // `unsigned_abs` loses nothing: `start <= end` holds by construction.
        self.end.duration_since(self.start).unsigned_abs()
    }

    /// The time common to both ranges, or `None` if they share none. Ranges
    /// that only touch share no time.
    #[must_use]
    pub fn intersection(&self, other: &Self) -> Option<Self> {
        let start = self.start.max(other.start);
        let end = self.end.min(other.end);
        (start < end).then_some(Self { start, end })
    }
}

/// The time covered by any of `intervals`, as the fewest possible ranges in
/// time order. The result has no empty, overlapping or touching ranges.
///
/// For input that does not overlap, the total duration is preserved. Time
/// covered more than once is counted once.
#[must_use]
pub fn union(intervals: impl IntoIterator<Item = Interval>) -> Vec<Interval> {
    let mut sorted: Vec<Interval> = intervals.into_iter().filter(|i| !i.is_empty()).collect();
    sorted.sort_unstable_by_key(|i| i.start);

    let mut merged: Vec<Interval> = Vec::with_capacity(sorted.len());
    for next in sorted {
        match merged.last_mut() {
            Some(last) if next.start <= last.end => last.end = last.end.max(next.end),
            _ => merged.push(next),
        }
    }
    merged
}

/// A range was given an end earlier than its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndBeforeStart {
    /// The requested start.
    pub start: UtcInstant,
    /// The requested end.
    pub end: UtcInstant,
}

impl fmt::Display for EndBeforeStart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "end {} is before start {}", self.end, self.start)
    }
}

impl Error for EndBeforeStart {}
