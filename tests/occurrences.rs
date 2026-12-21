//! When events start: `next_after` and `occurrences_after` for each kind of repeat, daylight
//! saving changes, all-day events, exceptions and ends, a series decades old, and a cross-check
//! against the `rrule` crate reading the RRULE we write.

use std::time::{Duration, Instant};

use laravel::time::civil::{Weekday, date};
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan, ZonedDateTime};
use laravel_calendar::{Calendar, Event, Repeat};

fn at(text: &str) -> Timestamp {
    text.parse().expect("a timestamp")
}

fn zoned(text: &str) -> ZonedDateTime {
    text.parse().expect("a zoned time")
}

/// The next `n` starts after `after`, on `zone`'s clock: `Mon 2027-03-29 09:00 +01:00`.
fn next(event: &Event, after: &str, n: usize, zone: &str) -> Vec<String> {
    event
        .occurrences_after(at(after))
        .take(n)
        .map(|start| {
            start
                .in_tz(zone)
                .expect("a zone")
                .strftime("%a %F %R %:z")
                .to_string()
        })
        .collect()
}

fn utc(event: &Event, after: &str, n: usize) -> Vec<String> {
    next(event, after, n, "UTC")
}

#[test]
fn a_one_off_starts_once() {
    let launch = Event::create("Launch").starts_at(at("2026-12-11T15:00:00Z"));

    assert_eq!(
        launch.next_after(at("2026-12-01T00:00:00Z")),
        Some(at("2026-12-11T15:00:00Z"))
    );
    assert_eq!(
        launch.next_after(at("2026-12-11T15:00:00Z")),
        None,
        "strictly after"
    );
    assert_eq!(launch.next_after(at("2027-01-01T00:00:00Z")), None);
}

#[test]
fn daily_and_every_few_days() {
    let starts = at("2026-12-11T15:00:00Z");
    let daily = Event::create("Pills")
        .starts_at(starts)
        .repeat(Repeat::daily());
    let every_third = Event::create("Water the plants")
        .starts_at(starts)
        .repeat(Repeat::daily().every(3));

    assert_eq!(
        utc(&daily, "2026-12-01T00:00:00Z", 3),
        [
            "Fri 2026-12-11 15:00 +00:00",
            "Sat 2026-12-12 15:00 +00:00",
            "Sun 2026-12-13 15:00 +00:00"
        ]
    );
    assert_eq!(
        utc(&every_third, "2026-12-11T15:00:00Z", 3),
        [
            "Mon 2026-12-14 15:00 +00:00",
            "Thu 2026-12-17 15:00 +00:00",
            "Sun 2026-12-20 15:00 +00:00"
        ]
    );
    assert_eq!(
        utc(
            &daily
                .clone()
                .repeat(Repeat::daily().on([Weekday::Saturday, Weekday::Sunday])),
            "2026-12-11T15:00:00Z",
            3
        ),
        [
            "Sat 2026-12-12 15:00 +00:00",
            "Sun 2026-12-13 15:00 +00:00",
            "Sat 2026-12-19 15:00 +00:00"
        ]
    );
}

#[test]
fn weekly_on_some_days_and_every_other_week() {
    let monday = at("2026-12-07T10:00:00Z");
    let gym = Event::create("Gym")
        .starts_at(monday)
        .repeat(Repeat::weekly().on([Weekday::Monday, Weekday::Wednesday, Weekday::Friday]));
    let retro = Event::create("Retro")
        .starts_at(monday)
        .repeat(Repeat::weekly().every(2));
    // Weeks start on Monday (RFC 5545's default WKST), so Sunday ends the week it's in.
    let fortnightly_ends = Event::create("Rota").starts_at(monday).repeat(
        Repeat::weekly()
            .every(2)
            .on([Weekday::Monday, Weekday::Sunday]),
    );

    assert_eq!(
        utc(&gym, "2026-12-07T10:00:00Z", 4),
        [
            "Wed 2026-12-09 10:00 +00:00",
            "Fri 2026-12-11 10:00 +00:00",
            "Mon 2026-12-14 10:00 +00:00",
            "Wed 2026-12-16 10:00 +00:00",
        ]
    );
    assert_eq!(
        utc(&retro, "2026-12-07T10:00:00Z", 2),
        ["Mon 2026-12-21 10:00 +00:00", "Mon 2027-01-04 10:00 +00:00"]
    );
    assert_eq!(
        utc(&fortnightly_ends, "2026-12-07T10:00:00Z", 3),
        [
            "Sun 2026-12-13 10:00 +00:00",
            "Mon 2026-12-21 10:00 +00:00",
            "Sun 2026-12-27 10:00 +00:00"
        ]
    );
}

#[test]
fn monthly_on_the_31st_skips_the_shorter_months() {
    let starts = at("2027-01-31T09:00:00Z");
    let rent = Event::create("Rent")
        .starts_at(starts)
        .repeat(Repeat::monthly());
    let last_day = Event::create("Invoices")
        .starts_at(starts)
        .repeat(Repeat::monthly().on_day(-1));

    assert_eq!(
        utc(&rent, "2027-01-31T09:00:00Z", 4),
        [
            "Wed 2027-03-31 09:00 +00:00",
            "Mon 2027-05-31 09:00 +00:00",
            "Sat 2027-07-31 09:00 +00:00",
            "Tue 2027-08-31 09:00 +00:00",
        ]
    );
    assert_eq!(
        utc(&last_day, "2027-01-31T09:00:00Z", 3),
        [
            "Sun 2027-02-28 09:00 +00:00",
            "Wed 2027-03-31 09:00 +00:00",
            "Fri 2027-04-30 09:00 +00:00"
        ]
    );
}

#[test]
fn monthly_on_the_nth_weekday() {
    let starts = at("2026-12-25T18:00:00Z");
    let last_friday = Event::create("Drinks")
        .starts_at(starts)
        .repeat(Repeat::monthly().on_the(-1, Weekday::Friday));
    let second_tuesday = Event::create("Patch day")
        .starts_at(at("2026-12-08T18:00:00Z"))
        .repeat(Repeat::monthly().on_the(2, Weekday::Tuesday));
    let friday_13th = Event::create("Spooky")
        .starts_at(at("2026-11-13T20:00:00Z"))
        .repeat(Repeat::monthly().on([Weekday::Friday]).on_day(13));

    assert_eq!(
        utc(&last_friday, "2026-12-25T18:00:00Z", 2),
        ["Fri 2027-01-29 18:00 +00:00", "Fri 2027-02-26 18:00 +00:00"]
    );
    assert_eq!(
        utc(&second_tuesday, "2026-12-08T18:00:00Z", 2),
        ["Tue 2027-01-12 18:00 +00:00", "Tue 2027-02-09 18:00 +00:00"]
    );
    assert_eq!(
        utc(&friday_13th, "2026-11-13T20:00:00Z", 2),
        ["Fri 2027-08-13 20:00 +00:00", "Fri 2028-10-13 20:00 +00:00"]
    );
}

#[test]
fn yearly_from_february_29_waits_for_a_leap_year() {
    let leap = Event::create("Leap party")
        .starts_at(at("2028-02-29T20:00:00Z"))
        .repeat(Repeat::yearly());

    assert_eq!(
        utc(&leap, "2028-02-29T20:00:00Z", 2),
        ["Sun 2032-02-29 20:00 +00:00", "Fri 2036-02-29 20:00 +00:00"]
    );
    // 2100 isn't a leap year.
    assert_eq!(
        utc(&leap, "2096-03-01T00:00:00Z", 1),
        ["Fri 2104-02-29 20:00 +00:00"]
    );

    let thanksgiving = Event::create("Thanksgiving")
        .starts_at(zoned("2026-11-26T15:00[America/New_York]"))
        .repeat(Repeat::yearly().in_month(11).on_the(4, Weekday::Thursday));
    assert_eq!(
        next(&thanksgiving, "2026-11-27T00:00:00Z", 2, "America/New_York"),
        ["Thu 2027-11-25 15:00 -05:00", "Thu 2028-11-23 15:00 -05:00"]
    );
}

#[test]
fn a_london_time_stays_on_the_clock_across_daylight_saving() {
    let nine = Event::create("Standup")
        .starts_at(zoned("2027-03-26T09:00[Europe/London]"))
        .repeat(Repeat::daily());

    assert_eq!(
        next(&nine, "2027-03-26T12:00:00Z", 3, "Europe/London"),
        [
            "Sat 2027-03-27 09:00 +00:00",
            "Sun 2027-03-28 09:00 +01:00",
            "Mon 2027-03-29 09:00 +01:00"
        ]
    );
    assert_eq!(
        next(&nine, "2027-10-30T12:00:00Z", 2, "Europe/London"),
        ["Sun 2027-10-31 09:00 +00:00", "Mon 2027-11-01 09:00 +00:00"]
    );
}

#[test]
fn a_london_time_the_clocks_skip_moves_on_and_one_they_repeat_is_the_first() {
    // The clocks go from 01:00 GMT to 02:00 BST on 2027-03-28, and from 02:00 BST back to 01:00
    // GMT on 2027-10-31.
    let half_one = |from: &str| {
        Event::create("Feed the cat")
            .starts_at(zoned(from))
            .repeat(Repeat::daily())
    };

    assert_eq!(
        next(
            &half_one("2027-03-27T01:30[Europe/London]"),
            "2027-03-27T01:30:00Z",
            2,
            "Europe/London"
        ),
        ["Sun 2027-03-28 02:30 +01:00", "Mon 2027-03-29 01:30 +01:00"]
    );
    assert_eq!(
        next(
            &half_one("2027-10-30T01:30[Europe/London]"),
            "2027-10-30T00:30:00Z",
            2,
            "Europe/London"
        ),
        ["Sun 2027-10-31 01:30 +01:00", "Mon 2027-11-01 01:30 +00:00"]
    );
}

#[test]
fn a_new_york_time_stays_on_the_clock_across_daylight_saving() {
    // The clocks go from 02:00 EST to 03:00 EDT on 2027-03-14, and back on 2027-11-07.
    let half_two = Event::create("Backups")
        .starts_at(zoned("2027-03-13T02:30[America/New_York]"))
        .repeat(Repeat::daily());
    let weekly = Event::create("Piano")
        .starts_at(zoned("2027-10-30T17:00[America/New_York]"))
        .repeat(Repeat::weekly());

    assert_eq!(
        next(&half_two, "2027-03-13T12:00:00Z", 2, "America/New_York"),
        ["Sun 2027-03-14 03:30 -04:00", "Mon 2027-03-15 02:30 -04:00"]
    );
    assert_eq!(
        next(&half_two, "2027-11-06T12:00:00Z", 2, "America/New_York"),
        ["Sun 2027-11-07 02:30 -05:00", "Mon 2027-11-08 02:30 -05:00"]
    );
    assert_eq!(
        next(&weekly, "2027-10-30T22:00:00Z", 2, "America/New_York"),
        ["Sat 2027-11-06 17:00 -04:00", "Sat 2027-11-13 17:00 -05:00"]
    );
    let half_one = Event::create("Night shift")
        .starts_at(zoned("2027-11-06T01:30[America/New_York]"))
        .repeat(Repeat::daily());
    assert_eq!(
        next(&half_one, "2027-11-06T12:00:00Z", 2, "America/New_York"),
        ["Sun 2027-11-07 01:30 -04:00", "Mon 2027-11-08 01:30 -05:00"]
    );
}

#[test]
fn all_day_events_start_at_midnight_utc() {
    let bins = Event::create("Bins out")
        .starts_at(date(2027, 1, 14))
        .repeat(Repeat::weekly())
        .except(date(2027, 1, 28));
    let birthday = Event::create("Nana's birthday")
        .starts_at(date(2026, 12, 24))
        .repeat(Repeat::yearly());

    assert_eq!(
        utc(&bins, "2027-01-14T00:00:00Z", 2),
        ["Thu 2027-01-21 00:00 +00:00", "Thu 2027-02-04 00:00 +00:00"]
    );
    assert_eq!(
        birthday.next_after(at("2026-12-24T00:00:00Z")),
        Some(at("2027-12-24T00:00:00Z"))
    );
    assert_eq!(
        Event::create("Holiday")
            .starts_at(date(2026, 12, 24))
            .next_after(at("2026-12-23T23:00:00Z")),
        Some(at("2026-12-24T00:00:00Z"))
    );
}

fn zone(name: &str) -> TimeZone {
    TimeZone::get(name).expect("a zone")
}

/// A weekly all-day event from `day`, its days in `name`.
fn bins_in(name: &str, day: laravel::time::civil::Date) -> Event {
    Event::create("Bins out")
        .starts_at(day)
        .all_day_in(zone(name))
        .repeat(Repeat::weekly())
}

#[test]
fn all_day_events_in_a_zone_start_at_its_midnight_across_daylight_saving() {
    // London goes forward on 2027-03-28 and back on 2027-10-31.
    let london = bins_in("Europe/London", date(2027, 3, 18));
    assert_eq!(
        next(&london, "2027-03-18T00:00:00Z", 2, "Europe/London"),
        ["Thu 2027-03-25 00:00 +00:00", "Thu 2027-04-01 00:00 +01:00"]
    );
    assert_eq!(
        next(&london, "2027-10-27T12:00:00Z", 2, "Europe/London"),
        ["Thu 2027-10-28 00:00 +01:00", "Thu 2027-11-04 00:00 +00:00"]
    );

    // New York goes forward on 2027-03-14 and back on 2027-11-07.
    let new_york = bins_in("America/New_York", date(2027, 3, 4));
    assert_eq!(
        next(&new_york, "2027-03-04T12:00:00Z", 2, "America/New_York"),
        ["Thu 2027-03-11 00:00 -05:00", "Thu 2027-03-18 00:00 -04:00"]
    );
    assert_eq!(
        next(&new_york, "2027-11-03T12:00:00Z", 2, "America/New_York"),
        ["Thu 2027-11-04 00:00 -04:00", "Thu 2027-11-11 00:00 -05:00"]
    );

    // Some zones change at midnight. Santiago skips it on 2027-09-05 (00:00 to 01:00): that day
    // starts at 01:00. Havana has it twice on 2027-11-07 (01:00 CDT back to 00:00 CST): that day
    // starts at the first.
    let daily_in = |name: &str, day| {
        Event::create("Market")
            .starts_at(day)
            .all_day_in(zone(name))
            .repeat(Repeat::daily())
    };
    assert_eq!(
        next(
            &daily_in("America/Santiago", date(2027, 9, 1)),
            "2027-09-04T12:00:00Z",
            2,
            "America/Santiago"
        ),
        ["Sun 2027-09-05 01:00 -03:00", "Mon 2027-09-06 00:00 -03:00"]
    );
    assert_eq!(
        next(
            &daily_in("America/Havana", date(2027, 11, 1)),
            "2027-11-06T12:00:00Z",
            2,
            "America/Havana"
        ),
        ["Sun 2027-11-07 00:00 -04:00", "Mon 2027-11-08 00:00 -05:00"]
    );
}

#[test]
fn an_all_day_event_in_a_zone_is_still_ahead_in_its_evening() {
    let utc = Event::create("Bins out")
        .starts_at(date(2027, 1, 14))
        .repeat(Repeat::weekly());
    let new_york = bins_in("America/New_York", date(2027, 1, 14));
    let wednesday_evening = at("2027-01-14T03:00:00Z"); // 22:00 in New York

    assert_eq!(
        new_york.next_after(wednesday_evening),
        Some(at("2027-01-14T05:00:00Z"))
    );
    assert_eq!(
        utc.next_after(wednesday_evening),
        Some(at("2027-01-21T00:00:00Z")),
        "midnight UTC has passed"
    );
}

#[test]
fn except_until_and_times_count_days_in_the_zone() {
    let except = bins_in("America/New_York", date(2027, 3, 4)).except(date(2027, 3, 18));
    assert_eq!(
        next(&except, "2027-03-11T12:00:00Z", 1, "America/New_York"),
        ["Thu 2027-03-25 00:00 -04:00"]
    );

    let until = Event::create("Term")
        .starts_at(date(2027, 3, 4))
        .all_day_in(zone("America/New_York"))
        .repeat(Repeat::weekly().until(date(2027, 3, 18)));
    assert_eq!(
        next(&until, "2027-03-04T12:00:00Z", 9, "America/New_York"),
        ["Thu 2027-03-11 00:00 -05:00", "Thu 2027-03-18 00:00 -04:00"],
        "the last day is kept"
    );

    let times = Event::create("Course")
        .starts_at(date(2027, 3, 26))
        .all_day_in(zone("Europe/London"))
        .repeat(Repeat::daily().times(4))
        .except(date(2027, 3, 27));
    assert_eq!(
        next(&times, "2027-03-01T00:00:00Z", 9, "Europe/London"),
        [
            "Fri 2027-03-26 00:00 +00:00",
            "Sun 2027-03-28 00:00 +00:00",
            "Mon 2027-03-29 00:00 +01:00"
        ]
    );
}

#[test]
fn an_all_day_event_in_a_zone_starts_when_its_midnight_there_does() {
    let repeats = [
        Repeat::weekly(),
        Repeat::monthly().on_the(-1, Weekday::Friday),
        Repeat::yearly(),
        Repeat::daily().every(3).times(20),
    ];
    for name in ["Europe/London", "America/New_York"] {
        for repeat in &repeats {
            let day = date(2028, 2, 29);
            let all_day = Event::create("Day")
                .starts_at(day)
                .all_day_in(zone(name))
                .repeat(repeat.clone())
                .except(date(2028, 3, 3));
            let midnight = day
                .to_datetime(laravel::time::civil::Time::midnight())
                .to_zoned_datetime(zone(name))
                .unwrap();
            let timed = Event::create("Day")
                .starts_at(midnight)
                .repeat(repeat.clone())
                .except(date(2028, 3, 3));
            let after = at("2028-01-01T00:00:00Z");
            assert_eq!(
                all_day
                    .occurrences_after(after)
                    .take(15)
                    .collect::<Vec<_>>(),
                timed.occurrences_after(after).take(15).collect::<Vec<_>>(),
                "{name} {repeat:?}"
            );
        }
    }
}

#[test]
fn a_zone_for_the_days_changes_nothing_else() {
    let starts = at("2027-01-14T15:00:00Z");
    let timed = Event::create("Call")
        .starts_at(starts)
        .repeat(Repeat::weekly());
    let all_day = Event::create("Bins out")
        .starts_at(date(2027, 1, 14))
        .repeat(Repeat::weekly());
    let in_zone = |event: &Event| event.clone().all_day_in(zone("America/New_York"));

    assert_eq!(
        in_zone(&timed)
            .occurrences_after(starts)
            .take(5)
            .collect::<Vec<_>>(),
        timed.occurrences_after(starts).take(5).collect::<Vec<_>>(),
        "a timed start keeps its own zone"
    );
    let ics = |event: &Event| {
        Calendar::create("Home")
            .event(event.clone())
            .to_ics()
            .unwrap()
    };
    assert_eq!(
        ics(&in_zone(&all_day)),
        ics(&all_day),
        "a calendar file has no zone for a day"
    );
    assert_eq!(
        in_zone(&all_day).links().google().unwrap(),
        all_day.links().google().unwrap()
    );
}

#[test]
fn except_days_are_left_out_and_still_counted() {
    let starts = at("2026-12-11T15:00:00Z");
    let course = Event::create("Course")
        .starts_at(starts)
        .repeat(Repeat::daily().times(5))
        .except(date(2026, 12, 12))
        .except(at("2026-12-14T15:00:00Z"))
        .except(at("2026-12-15T09:00:00Z")); // no occurrence then: nothing to leave out

    assert_eq!(
        utc(&course, "2026-12-01T00:00:00Z", 9),
        [
            "Fri 2026-12-11 15:00 +00:00",
            "Sun 2026-12-13 15:00 +00:00",
            "Tue 2026-12-15 15:00 +00:00"
        ]
    );

    // A left-out day keeps the rest of its week.
    let twice_a_week = Event::create("Gym")
        .starts_at(at("2026-12-07T09:00:00Z"))
        .repeat(Repeat::weekly().on([Weekday::Monday, Weekday::Thursday]))
        .except(date(2026, 12, 14));
    assert_eq!(
        utc(&twice_a_week, "2026-12-11T00:00:00Z", 2),
        ["Thu 2026-12-17 09:00 +00:00", "Mon 2026-12-21 09:00 +00:00"]
    );

    let zoned_course = Event::create("Course")
        .starts_at(zoned("2027-03-27T09:00[Europe/London]"))
        .repeat(Repeat::daily())
        .except(date(2027, 3, 28));
    assert_eq!(
        next(&zoned_course, "2027-03-27T09:00:00Z", 1, "Europe/London"),
        ["Mon 2027-03-29 09:00 +01:00"]
    );
}

#[test]
fn times_and_until_end_the_series() {
    let starts = at("2026-12-11T15:00:00Z");
    let three = Event::create("Three")
        .starts_at(starts)
        .repeat(Repeat::daily().times(3));
    let until_day = Event::create("Until")
        .starts_at(starts)
        .repeat(Repeat::daily().until(date(2026, 12, 13)));
    let until_instant = Event::create("Until")
        .starts_at(starts)
        .repeat(Repeat::daily().until(at("2026-12-13T14:59:00Z")));

    assert_eq!(utc(&three, "2026-12-01T00:00:00Z", 9).len(), 3);
    assert_eq!(three.next_after(at("2026-12-13T15:00:00Z")), None);
    assert_eq!(
        until_day
            .occurrences_after(at("2026-12-11T15:00:00Z"))
            .collect::<Vec<_>>(),
        [at("2026-12-12T15:00:00Z"), at("2026-12-13T15:00:00Z")],
        "a date keeps that day's occurrence"
    );
    assert_eq!(
        until_instant.occurrences_after(starts).collect::<Vec<_>>(),
        [at("2026-12-12T15:00:00Z")]
    );
    assert_eq!(until_day.next_after(at("2030-01-01T00:00:00Z")), None);

    let zoned_until = Event::create("Until")
        .starts_at(zoned("2027-03-26T23:30[America/New_York]"))
        .repeat(Repeat::weekly().until(date(2027, 4, 2)));
    assert_eq!(
        next(&zoned_until, "2027-03-27T12:00:00Z", 9, "America/New_York"),
        ["Fri 2027-04-02 23:30 -04:00"],
        "the end of that day in the event's zone"
    );
}

#[test]
fn a_series_decades_old_starts_near_after() {
    let daily = Event::create("Since 1900")
        .starts_at(zoned("1900-01-01T09:00[Europe/London]"))
        .repeat(Repeat::daily());
    assert_eq!(
        daily.next_after(at("2026-12-11T12:00:00Z")),
        Some(at("2026-12-12T09:00:00Z"))
    );

    // Walking from 1900 would be 46,000 days a call.
    let started = Instant::now();
    for hour in 0..2_000 {
        let after = at("2026-12-11T12:00:00Z") + hour.hours();
        assert!(daily.next_after(after).is_some_and(|next| next > after));
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );

    for repeat in [
        Repeat::weekly().every(3),
        Repeat::monthly().on_the(-1, Weekday::Sunday),
        Repeat::yearly(),
    ] {
        let event = Event::create("Old")
            .starts_at(at("1900-01-01T09:00:00Z"))
            .repeat(repeat);
        let started = Instant::now();
        let next = event
            .next_after(at("2026-12-11T12:00:00Z"))
            .expect("one more");
        assert!(next > at("2026-12-11T12:00:00Z") && next < at("2028-01-01T00:00:00Z"));
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "{:?}",
            started.elapsed()
        );
    }
}

#[test]
fn a_repeat_that_never_matches_ends() {
    let starts = at("2026-12-11T15:00:00Z");
    let never = [
        Repeat::daily().in_month(2).on_day(30),
        Repeat::weekly()
            .in_month(2)
            .on([Weekday::Monday])
            .on_day(30),
        Repeat::monthly().on_the(6, Weekday::Monday),
        Repeat::yearly().in_month(4).on_day(31),
    ];

    for repeat in never {
        let started = Instant::now();
        let event = Event::create("February 30th")
            .starts_at(starts)
            .repeat(repeat);
        assert_eq!(utc(&event, "2026-12-11T15:00:00Z", 1), Vec::<String>::new());
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
    }
}

#[test]
fn an_event_that_cant_be_written_never_starts() {
    let starts = at("2026-12-11T15:00:00Z");

    assert_eq!(Event::create("No start").next_after(starts), None);
    assert_eq!(
        Event::create("Every 0 days")
            .starts_at(starts)
            .repeat(Repeat::daily().every(0))
            .next_after(starts),
        None
    );
}

/// The `rrule` crate's starts after `after`, from the DTSTART, RRULE and EXDATE lines we write.
fn rrule_crate(event: &Event, after: Timestamp, n: usize) -> Vec<Timestamp> {
    let ics = Calendar::create("Check")
        .event(event.clone())
        .to_ics()
        .expect("written");
    let unfolded = ics.replace("\r\n ", "");
    let lines: Vec<&str> = unfolded
        .split("\r\n")
        .skip_while(|line| *line != "BEGIN:VEVENT")
        .filter(|line| {
            ["DTSTART", "RRULE", "EXDATE"]
                .iter()
                .any(|name| line.starts_with(name))
        })
        .collect();
    let set: rrule::RRuleSet = lines
        .join("\n")
        .parse()
        .unwrap_or_else(|error| panic!("{lines:?}: {error}"));
    set.into_iter()
        .map(|start| Timestamp::from_second(start.timestamp()).expect("in range"))
        .filter(|start| *start > after)
        .take(n)
        .collect()
}

#[test]
fn the_rrule_crate_reads_the_same_starts_from_the_rule_we_write() {
    use Weekday::{Friday, Monday, Saturday, Sunday, Thursday, Tuesday, Wednesday};
    let london = |text: &str| zoned(&format!("{text}[Europe/London]"));
    let new_york = |text: &str| zoned(&format!("{text}[America/New_York]"));

    let cases: Vec<(Event, &str)> = vec![
        (
            Event::create("a")
                .starts_at(at("2026-12-11T15:00:00Z"))
                .repeat(Repeat::daily().every(3)),
            "2027-06-01T00:00:00Z",
        ),
        (
            Event::create("b")
                .starts_at(at("2026-12-12T15:00:00Z"))
                .repeat(Repeat::daily().on([Saturday, Sunday])),
            "2027-02-01T00:00:00Z",
        ),
        (
            Event::create("c")
                .starts_at(london("2026-12-07T09:00"))
                .repeat(Repeat::weekly().on([Monday, Wednesday, Friday])),
            "2027-03-25T00:00:00Z",
        ),
        (
            Event::create("d")
                .starts_at(new_york("2026-12-07T18:00"))
                .repeat(Repeat::weekly().every(2).on([Monday, Sunday])),
            "2027-03-01T00:00:00Z",
        ),
        (
            Event::create("e")
                .starts_at(london("2027-01-31T09:00"))
                .repeat(Repeat::monthly()),
            "2027-01-31T12:00:00Z",
        ),
        (
            Event::create("f")
                .starts_at(london("2026-12-25T18:00"))
                .repeat(Repeat::monthly().on_the(-1, Friday)),
            "2027-02-01T00:00:00Z",
        ),
        (
            Event::create("g")
                .starts_at(at("2026-12-08T18:00:00Z"))
                .repeat(Repeat::monthly().every(2).on_the(2, Tuesday).times(8)),
            "2027-01-01T00:00:00Z",
        ),
        (
            Event::create("h")
                .starts_at(at("2026-11-13T20:00:00Z"))
                .repeat(Repeat::monthly().on([Friday]).on_day(13)),
            "2026-11-13T20:00:00Z",
        ),
        (
            Event::create("i")
                .starts_at(at("2027-01-31T09:00:00Z"))
                .repeat(Repeat::monthly().on_day(-1)),
            "2027-01-31T09:00:00Z",
        ),
        (
            Event::create("j")
                .starts_at(at("2028-02-29T20:00:00Z"))
                .repeat(Repeat::yearly()),
            "2028-03-01T00:00:00Z",
        ),
        (
            Event::create("k")
                .starts_at(new_york("2026-11-26T15:00"))
                .repeat(Repeat::yearly().in_month(11).on_the(4, Thursday)),
            "2027-01-01T00:00:00Z",
        ),
        (
            Event::create("l")
                .starts_at(at("2027-05-17T08:00:00Z"))
                .repeat(Repeat::yearly().on_the(20, Monday)),
            "2027-06-01T00:00:00Z",
        ),
        (
            Event::create("m")
                .starts_at(london("2027-03-07T10:00"))
                .repeat(Repeat::yearly().in_month(3).on([Sunday])),
            "2027-03-10T00:00:00Z",
        ),
        (
            Event::create("n")
                .starts_at(london("2027-03-26T01:30"))
                .repeat(Repeat::daily()),
            "2027-03-26T12:00:00Z",
        ),
        (
            Event::create("o")
                .starts_at(london("2027-10-29T01:30"))
                .repeat(Repeat::daily()),
            "2027-10-29T12:00:00Z",
        ),
        (
            Event::create("p")
                .starts_at(new_york("2027-03-12T02:30"))
                .repeat(Repeat::daily()),
            "2027-03-12T12:00:00Z",
        ),
        (
            Event::create("q")
                .starts_at(new_york("2027-03-26T23:30"))
                .repeat(Repeat::weekly().until(date(2027, 5, 7))),
            "2027-03-27T00:00:00Z",
        ),
        (
            Event::create("r")
                .starts_at(at("2026-12-11T15:00:00Z"))
                .repeat(Repeat::daily().times(10))
                .except(date(2026, 12, 13))
                .except(at("2026-12-17T15:00:00Z")),
            "2026-12-01T00:00:00Z",
        ),
        (
            Event::create("t")
                .starts_at(at("2016-02-29T12:00:00Z"))
                .repeat(Repeat::yearly().in_month(2).on_the(5, Monday)),
            "2017-01-01T00:00:00Z",
        ),
        (
            Event::create("u")
                .starts_at(london("2026-12-07T09:00"))
                .repeat(Repeat::weekly().on([Monday, Thursday]))
                .except(date(2026, 12, 28)),
            "2026-12-20T00:00:00Z",
        ),
        (
            Event::create("s")
                .starts_at(london("2027-01-06T19:30"))
                .repeat(Repeat::weekly().on([Wednesday, Thursday]).times(12)),
            "2027-01-20T00:00:00Z",
        ),
    ];
    for (event, after) in &cases {
        let ours: Vec<Timestamp> = event.occurrences_after(at(after)).take(12).collect();
        assert!(!ours.is_empty(), "{event:?}");
        assert_eq!(ours, rrule_crate(event, at(after), 12), "{event:?}");
    }
}
