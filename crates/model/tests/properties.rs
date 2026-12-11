//! Properties of the time arithmetic over arbitrary spans and zones.

use std::time::Duration;

use horarium_model::{Interval, Span, Timestamp, UtcInstant, Zone, union};
use proptest::prelude::*;

const NANOSECOND: Duration = Duration::from_nanos(1);

/// Zones with ordinary daylight saving, none, odd offsets, and transitions
/// that skip or repeat midnight or a whole day.
const ZONES: &[&str] = &[
    "UTC",
    "Europe/Madrid",
    "America/New_York",
    "America/Havana",
    "America/Santiago",
    "America/Goose_Bay",
    "Pacific/Apia",
    "Australia/Lord_Howe",
    "Asia/Kathmandu",
];

/// 2000-01-01 to 2040-01-01, in seconds since the Unix epoch.
const SECONDS: std::ops::Range<i64> = 946_684_800..2_208_988_800;

fn zones() -> impl Strategy<Value = Zone> {
    prop_oneof![
        4 => prop::sample::select(ZONES)
            .prop_map(|name| Zone::iana(name).expect("listed zone exists")),
        1 => (-14 * 3600..=14 * 3600)
            .prop_map(|offset| Zone::fixed(offset).expect("offset in range")),
    ]
}

fn instant(seconds: i64, nanos: i32) -> UtcInstant {
    UtcInstant::new(seconds, nanos).expect("in range")
}

fn instants() -> impl Strategy<Value = UtcInstant> {
    // Half of the cases start near the unusual transitions of 2010 and 2011.
    let seconds = prop_oneof![
        SECONDS,
        1_289_000_000..1_289_200_000_i64,
        1_325_100_000..1_325_300_000_i64,
    ];
    (seconds, 0..1_000_000_000).prop_map(|(s, n)| instant(s, n))
}

/// Spans of up to ten days.
fn spans() -> impl Strategy<Value = Span> {
    (
        instants(),
        zones(),
        0..10 * 86_400_u64,
        0..1_000_000_000_u32,
    )
        .prop_map(|(start, zone, secs, nanos)| {
            Span::from_duration(Timestamp::new(start, zone), Duration::new(secs, nanos))
                .expect("end in range")
        })
}

/// Ranges close enough together to overlap often.
fn intervals() -> impl Strategy<Value = Interval> {
    (0..2_000_i64, 0..200_i64).prop_map(|(start, length)| {
        Interval::new(instant(start, 0), instant(start + length, 0)).expect("start <= end")
    })
}

/// Instants that cover every local date a piece shows: its start, its last
/// nanosecond, and both sides of each offset transition inside it. Between
/// two transitions the offset is fixed and the local date only moves forward,
/// so if all of these show one date, every instant of the piece does.
///
/// The transitions are read from jiff directly and not through [`Zone`], so
/// the check does not take them from the code it checks. Both read the
/// database bundled into the binary.
fn date_probes(zone: &Zone, piece: &Span) -> Vec<UtcInstant> {
    let start = piece.start().instant();
    let mut probes = vec![start];
    if piece.end() > start {
        probes.push(piece.end() - NANOSECOND);
    }
    if let Some(name) = zone.iana_name() {
        let rules = jiff::tz::TimeZoneDatabase::bundled()
            .get(name)
            .expect("listed zone exists");
        for transition in rules.following(start) {
            let at = transition.timestamp();
            if at >= piece.end() {
                break;
            }
            probes.push(at - NANOSECOND);
            probes.push(at);
        }
    }
    probes
}

fn total<'a>(intervals: impl IntoIterator<Item = &'a Interval>) -> Duration {
    intervals.into_iter().map(Interval::duration).sum()
}

proptest! {
    #[test]
    fn split_preserves_total_duration(span in spans()) {
        let sum: Duration = span.split_at_midnights().iter().map(Span::duration).sum();
        prop_assert_eq!(sum, span.duration());
    }

    #[test]
    fn split_pieces_are_contiguous_and_never_overlap(span in spans()) {
        let pieces = span.split_at_midnights();
        prop_assert_eq!(pieces[0].start(), span.start());
        prop_assert_eq!(pieces[pieces.len() - 1].end(), span.end());
        for pair in pieces.windows(2) {
            prop_assert_eq!(pair[0].end(), pair[1].start().instant());
        }
        for (i, piece) in pieces.iter().enumerate() {
            prop_assert_eq!(piece.zone(), span.zone());
            for later in &pieces[i + 1..] {
                prop_assert_eq!(piece.intersection(later), None);
            }
        }
    }

    #[test]
    fn each_piece_is_one_date_and_each_cut_is_a_date_change(span in spans()) {
        let pieces = span.split_at_midnights();
        for piece in &pieces {
            let date = piece.local_date();
            for probe in date_probes(span.zone(), piece) {
                prop_assert_eq!(span.zone().local_date(probe), date, "at {}", probe);
            }
            if !span.duration().is_zero() {
                prop_assert!(!piece.duration().is_zero());
                prop_assert_eq!(span.zone().local_date(piece.end() - NANOSECOND), date);
            }
        }
        for pair in pieces.windows(2) {
            prop_assert_ne!(pair[0].local_date(), pair[1].local_date());
        }
    }

    #[test]
    fn intersection_is_commutative(a in spans(), b in spans()) {
        prop_assert_eq!(a.intersection(&b), b.intersection(&a));
    }

    #[test]
    fn intersection_is_the_shared_time(a in intervals(), b in intervals()) {
        prop_assert_eq!(a.intersection(&b), b.intersection(&a));
        for second in 0..2_200 {
            let t = instant(second, 0);
            let inside = |i: &Interval| i.start() <= t && t < i.end();
            prop_assert_eq!(
                a.intersection(&b).is_some_and(|i| inside(&i)),
                inside(&a) && inside(&b)
            );
        }
    }

    #[test]
    fn duration_is_never_negative(a in instants(), b in instants()) {
        match Interval::new(a, b) {
            Ok(interval) => {
                prop_assert!(a <= b);
                prop_assert_eq!(a + interval.duration(), b);
            }
            Err(_) => prop_assert!(b < a),
        }
    }

    #[test]
    fn union_covers_the_same_time_without_overlaps(
        input in prop::collection::vec(intervals(), 0..12)
    ) {
        let merged = union(input.iter().copied());
        for range in &merged {
            prop_assert!(!range.is_empty());
        }
        for pair in merged.windows(2) {
            prop_assert!(pair[0].end() < pair[1].start());
        }
        for second in 0..2_200 {
            let t = instant(second, 0);
            let covers = |i: &Interval| i.start() <= t && t < i.end();
            prop_assert_eq!(merged.iter().any(covers), input.iter().any(covers));
        }
        prop_assert!(total(&merged) <= total(&input));
        prop_assert_eq!(union(input.iter().rev().copied()), merged);
    }

    #[test]
    fn union_of_non_overlapping_ranges_preserves_total_duration(
        steps in prop::collection::vec((0..100_i64, 0..100_i64), 0..12)
    ) {
        let mut cursor = 0;
        let disjoint: Vec<Interval> = steps
            .into_iter()
            .map(|(gap, length)| {
                let start = cursor + gap;
                cursor = start + length;
                Interval::new(instant(start, 0), instant(cursor, 0)).expect("start <= end")
            })
            .collect();
        prop_assert_eq!(total(&union(disjoint.iter().copied())), total(&disjoint));
    }
}
