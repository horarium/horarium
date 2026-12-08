//! Day boundaries on the days where they are easy to get wrong.

use std::time::Duration;

use horarium_model::{Date, Interval, Span, SpanError, Timestamp, UtcInstant, Zone, ZoneError};

const HOUR: Duration = Duration::from_hours(1);

fn at(utc: &str) -> UtcInstant {
    utc.parse().expect("test instant parses")
}

fn day(date: &str) -> Date {
    date.parse().expect("test date parses")
}

fn zone(name: &str) -> Zone {
    Zone::iana(name).expect("test zone exists")
}

fn span(zone_name: &str, start: &str, end: &str) -> Span {
    Span::new(Timestamp::new(at(start), zone(zone_name)), at(end)).expect("start <= end")
}

/// Splits the span and returns `(date, start, end)` of every piece.
fn pieces(span: &Span) -> Vec<(Date, UtcInstant, UtcInstant)> {
    span.split_at_midnights()
        .iter()
        .map(|p| (p.local_date(), p.start().instant(), p.end()))
        .collect()
}

/// A span from local noon the day before to local noon the day after `date`
/// must give `date` exactly the range between its two midnights.
fn assert_day(zone_name: &str, outer: [&str; 2], date: &str, midnights: [&str; 2], hours: u32) {
    let split = span(zone_name, outer[0], outer[1]).split_at_midnights();
    assert_eq!(split.len(), 3, "{zone_name} {date}");
    let middle = &split[1];
    assert_eq!(middle.local_date(), day(date));
    assert_eq!(middle.start().instant(), at(midnights[0]));
    assert_eq!(middle.end(), at(midnights[1]));
    assert_eq!(middle.duration(), HOUR * hours);
}

#[test]
fn madrid_spring_forward_day_has_23_hours() {
    assert_day(
        "Europe/Madrid",
        ["2026-03-28T11:00:00Z", "2026-03-30T10:00:00Z"],
        "2026-03-29",
        ["2026-03-28T23:00:00Z", "2026-03-29T22:00:00Z"],
        23,
    );
}

#[test]
fn madrid_fall_back_day_has_25_hours() {
    assert_day(
        "Europe/Madrid",
        ["2026-10-24T10:00:00Z", "2026-10-26T11:00:00Z"],
        "2026-10-25",
        ["2026-10-24T22:00:00Z", "2026-10-25T23:00:00Z"],
        25,
    );
}

#[test]
fn new_york_spring_forward_day_has_23_hours() {
    assert_day(
        "America/New_York",
        ["2026-03-07T17:00:00Z", "2026-03-09T16:00:00Z"],
        "2026-03-08",
        ["2026-03-08T05:00:00Z", "2026-03-09T04:00:00Z"],
        23,
    );
}

#[test]
fn new_york_fall_back_day_has_25_hours() {
    assert_day(
        "America/New_York",
        ["2026-10-31T16:00:00Z", "2026-11-02T17:00:00Z"],
        "2026-11-01",
        ["2026-11-01T04:00:00Z", "2026-11-02T05:00:00Z"],
        25,
    );
}

#[test]
fn duration_is_elapsed_time_not_clock_difference() {
    // Madrid, 01:30 to 03:30 on the clock over the skipped hour.
    let spring = span(
        "Europe/Madrid",
        "2026-03-29T00:30:00Z",
        "2026-03-29T01:30:00Z",
    );
    assert_eq!(spring.duration(), HOUR);
    // New York, 00:30 to 02:30 on the clock over the repeated hour.
    let autumn = span(
        "America/New_York",
        "2026-11-01T04:30:00Z",
        "2026-11-01T07:30:00Z",
    );
    assert_eq!(autumn.duration(), HOUR * 3);
}

#[test]
fn span_crossing_midnight_is_split_there() {
    let late = span(
        "Europe/Madrid",
        "2026-06-10T21:30:00Z",
        "2026-06-10T22:45:00Z",
    );
    assert_eq!(late.local_date(), day("2026-06-10"));
    assert_eq!(
        pieces(&late),
        [
            (
                day("2026-06-10"),
                at("2026-06-10T21:30:00Z"),
                at("2026-06-10T22:00:00Z")
            ),
            (
                day("2026-06-11"),
                at("2026-06-10T22:00:00Z"),
                at("2026-06-10T22:45:00Z")
            ),
        ]
    );
}

#[test]
fn span_ending_at_midnight_stays_whole() {
    let evening = span(
        "Europe/Madrid",
        "2026-06-10T20:00:00Z",
        "2026-06-10T22:00:00Z",
    );
    assert_eq!(evening.split_at_midnights(), [evening]);
}

#[test]
fn empty_span_stays_whole() {
    let empty = span(
        "Europe/Madrid",
        "2026-06-10T22:00:00Z",
        "2026-06-10T22:00:00Z",
    );
    assert_eq!(empty.duration(), Duration::ZERO);
    assert_eq!(empty.split_at_midnights(), [empty]);
}

#[test]
fn day_stays_the_recording_zone_day_after_the_machine_moves() {
    // Recorded at 23:00 in Madrid. By the time of the report the machine is in
    // Tokyo, where that instant was already the next morning.
    let recorded = span(
        "Europe/Madrid",
        "2026-06-10T21:00:00Z",
        "2026-06-10T21:30:00Z",
    );
    let tokyo = zone("Asia/Tokyo");
    assert_eq!(
        tokyo.local_date(recorded.start().instant()),
        day("2026-06-11")
    );

    assert_eq!(recorded.local_date(), day("2026-06-10"));
    assert_eq!(recorded.split_at_midnights().len(), 1);

    // Cutting it to a report range expressed in UTC keeps the recording zone.
    let range = Interval::new(at("2026-06-10T21:15:00Z"), at("2026-06-11T21:15:00Z"))
        .expect("start <= end");
    let clipped = recorded.clip(&range).expect("overlaps the range");
    assert_eq!(clipped.zone(), recorded.zone());
    assert_eq!(clipped.local_date(), day("2026-06-10"));
}

#[test]
fn skipped_midnight_starts_the_day_at_the_transition() {
    // Cuba goes from 00:00 straight to 01:00.
    let night = span(
        "America/Havana",
        "2026-03-08T04:00:00Z",
        "2026-03-08T06:00:00Z",
    );
    assert_eq!(
        pieces(&night),
        [
            (
                day("2026-03-07"),
                at("2026-03-08T04:00:00Z"),
                at("2026-03-08T05:00:00Z")
            ),
            (
                day("2026-03-08"),
                at("2026-03-08T05:00:00Z"),
                at("2026-03-08T06:00:00Z")
            ),
        ]
    );
}

#[test]
fn skipped_day_is_passed_over() {
    // Samoa moved across the date line and had no 30 December 2011.
    let night = span(
        "Pacific/Apia",
        "2011-12-30T09:00:00Z",
        "2011-12-30T11:00:00Z",
    );
    let dates: Vec<Date> = pieces(&night).iter().map(|p| p.0).collect();
    assert_eq!(dates, [day("2011-12-29"), day("2011-12-31")]);
}

#[test]
fn clock_set_back_across_midnight_changes_the_date_each_time() {
    // Goose Bay left daylight saving at 00:01, returning to 23:01.
    let night = span(
        "America/Goose_Bay",
        "2010-11-07T02:00:00Z",
        "2010-11-07T05:00:00Z",
    );
    assert_eq!(
        pieces(&night),
        [
            (
                day("2010-11-06"),
                at("2010-11-07T02:00:00Z"),
                at("2010-11-07T03:00:00Z")
            ),
            (
                day("2010-11-07"),
                at("2010-11-07T03:00:00Z"),
                at("2010-11-07T03:01:00Z")
            ),
            (
                day("2010-11-06"),
                at("2010-11-07T03:01:00Z"),
                at("2010-11-07T04:00:00Z")
            ),
            (
                day("2010-11-07"),
                at("2010-11-07T04:00:00Z"),
                at("2010-11-07T05:00:00Z")
            ),
        ]
    );
}

#[test]
fn fixed_offset_zone_cuts_at_its_own_midnight() {
    let zone = Zone::fixed(5 * 3600 + 45 * 60).expect("offset in range");
    assert_eq!(zone.iana_name(), None);
    let start = Timestamp::new(at("2026-06-10T18:00:00Z"), zone);
    let split = Span::new(start, at("2026-06-10T19:00:00Z"))
        .expect("start <= end")
        .split_at_midnights();
    assert_eq!(split.len(), 2);
    assert_eq!(split[0].end(), at("2026-06-10T18:15:00Z"));
}

#[test]
fn zero_offset_is_not_taken_for_the_named_utc_zone() {
    let offset = Zone::fixed(0).expect("offset in range");
    assert_eq!(offset.iana_name(), None);
    assert_eq!(zone("UTC").iana_name(), Some("UTC"));
    assert_ne!(offset, zone("UTC"));
}

#[test]
fn measured_duration_is_kept_as_measured() {
    let start = Timestamp::new(at("2026-03-29T00:59:00Z"), zone("Europe/Madrid"));
    let measured = Duration::new(125, 7);
    let recorded = Span::from_duration(start.clone(), measured).expect("end in range");
    assert_eq!(recorded.start(), start);
    assert_eq!(recorded.duration(), measured);
    assert_eq!(
        Span::from_duration(start, Duration::MAX),
        Err(SpanError::OutOfRange)
    );
}

#[test]
fn reversed_span_is_rejected() {
    let start = Timestamp::new(at("2026-06-10T10:00:00Z"), zone("Europe/Madrid"));
    assert!(Span::new(start, at("2026-06-10T09:59:59Z")).is_err());
}

#[test]
fn unusable_zones_are_rejected() {
    assert_eq!(zone("Europe/Madrid").iana_name(), Some("Europe/Madrid"));
    for name in ["Mars/Olympus", "Etc/Unknown", ""] {
        assert_eq!(
            Zone::iana(name),
            Err(ZoneError::UnknownName(name.to_owned()))
        );
    }
    assert_eq!(
        Zone::fixed(100 * 3600),
        Err(ZoneError::OffsetOutOfRange(360_000))
    );
}
