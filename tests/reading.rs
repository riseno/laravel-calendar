//! Invites read back: `Component::starts_at`, `ends_at`, `repeat` and `except` on what Google
//! Calendar, Outlook (Exchange) and Apple Calendar send, then built into an `Event` again.
//!
//! The fixtures follow each client's shapes (property order, parameters, `TZID`s, `VTIMEZONE`s
//! and rule parts, as in the client-recorded files of node-ical's and python-icalendar's test
//! suites), with names, addresses and uids of our own.

use laravel::time::civil::date;
use laravel::time::{Timestamp, ZonedDateTime};
use laravel_calendar::{Calendar, Component, Error, Event, EventTime, parse};

fn fixture(name: &str) -> Component {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    parse(&std::fs::read_to_string(path).expect("the fixture")).expect("iCalendar")
}

/// The event built from what `component` says, as an app would from an invite.
fn event_of(component: &Component) -> Event {
    let mut event = Event::create(component.get("SUMMARY").unwrap_or_default())
        .starts_at(component.starts_at().expect("a start"))
        .ends_at(component.ends_at().expect("an end"));
    if let Some(repeat) = component.repeat().expect("a repeat it can hold") {
        event = event.repeat(repeat);
    }
    for at in component.except().expect("exceptions") {
        event = event.except(at);
    }
    event
}

/// The lines of `event` as we write it again, from DTSTART to EXDATE.
fn written(event: &Event) -> Vec<String> {
    let ics = Calendar::create("Again")
        .event(event.clone())
        .to_ics()
        .expect("writable");
    ics.replace("\r\n ", "")
        .split("\r\n")
        .skip_while(|line| *line != "BEGIN:VEVENT")
        .filter(|line| {
            ["DTSTART", "DTEND", "RRULE", "EXDATE"]
                .iter()
                .any(|name| line.starts_with(name))
        })
        .map(str::to_owned)
        .collect()
}

fn zoned(event: &Component) -> String {
    let EventTime::Zoned(starts) = event.starts_at().expect("a start") else {
        panic!("not zoned: {:?}", event.starts_at())
    };
    starts.to_string()
}

fn at(text: &str) -> Timestamp {
    text.parse().expect("a timestamp")
}

fn event_with(lines: &str) -> Component {
    let text =
        format!("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\n{lines}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
    parse(&text).expect("iCalendar").events()[0].clone()
}

#[test]
fn a_google_invite_reads_back_as_it_was_sent() {
    let calendar = fixture("google-invite.ics");
    let invite = calendar.events()[0];

    assert_eq!(zoned(invite), "2027-01-12T17:00:00+00:00[Europe/London]");
    let event = event_of(invite);
    assert_eq!(
        written(&event),
        [
            "DTSTART;TZID=Europe/London:20270112T170000",
            "DTEND;TZID=Europe/London:20270112T174500",
            "RRULE:FREQ=WEEKLY;BYDAY=TU",
            "EXDATE;TZID=Europe/London:20270216T170000",
        ]
    );
    // Half term is left out.
    assert_eq!(
        event.next_after(at("2027-02-10T00:00:00Z")),
        Some(at("2027-02-23T17:00:00Z"))
    );
}

#[test]
fn an_outlook_invite_in_a_windows_zone_reads_back_in_iana_s() {
    let calendar = fixture("outlook-invite.ics");
    let invite = calendar.events()[0];

    assert_eq!(zoned(invite), "2027-01-12T19:00:00+00:00[Europe/London]");
    let event = event_of(invite);
    assert_eq!(
        written(&event),
        [
            "DTSTART;TZID=Europe/London:20270112T190000",
            "DTEND;TZID=Europe/London:20270112T203000",
            "RRULE:FREQ=WEEKLY;INTERVAL=2;UNTIL=20270323T190000Z;BYDAY=TU",
            "EXDATE;TZID=Europe/London:20270209T190000",
        ]
    );
    assert_eq!(
        event
            .occurrences_after(at("2027-01-01T00:00:00Z"))
            .collect::<Vec<_>>(),
        [
            at("2027-01-12T19:00:00Z"),
            at("2027-01-26T19:00:00Z"),
            at("2027-02-23T19:00:00Z"),
            at("2027-03-09T19:00:00Z"),
            at("2027-03-23T19:00:00Z"),
        ],
        "WKST=SU doesn't move a Tuesday"
    );
}

#[test]
fn exchange_2010_display_names_read_as_their_zones() {
    let calendar = fixture("exchange-2010-calendar.ics");
    let [call, football] = calendar.events()[..] else {
        panic!("two events")
    };

    assert_eq!(zoned(call), "2027-01-14T19:30:00+11:00[Australia/Sydney]");
    assert_eq!(
        zoned(football),
        "2027-01-11T16:30:00-05:00[America/New_York]"
    );
    assert_eq!(call.repeat().expect("readable").map(|_| ()), None);
    let football = event_of(football);
    assert_eq!(
        football
            .occurrences_after(at("2027-03-20T00:00:00Z"))
            .count(),
        3,
        "Mar 22, 24 and 29"
    );
}

#[test]
fn an_apple_invite_reads_back_as_it_was_sent() {
    let calendar = fixture("apple-invite.ics");
    let event = event_of(calendar.events()[0]);

    assert_eq!(
        written(&event),
        [
            "DTSTART;TZID=America/New_York:20270111T163000",
            "DTEND;TZID=America/New_York:20270111T171500",
            "RRULE:FREQ=WEEKLY;UNTIL=20270330T035959Z",
        ]
    );
    assert_eq!(
        event
            .occurrences_after(at("2027-03-20T00:00:00Z"))
            .collect::<Vec<_>>(),
        [at("2027-03-22T20:30:00Z"), at("2027-03-29T20:30:00Z")],
        "Apple's UNTIL is the end of the last day"
    );
}

#[test]
fn an_apple_all_day_invite_ends_on_its_own_day() {
    let calendar = fixture("apple-all-day-invite.ics");
    let invite = calendar.events()[0];

    assert_eq!(invite.starts_at(), Ok(EventTime::Date(date(2027, 1, 14))));
    assert_eq!(invite.ends_at(), Ok(EventTime::Date(date(2027, 1, 14))));
    let event = event_of(invite);
    assert_eq!(
        written(&event),
        [
            "DTSTART;VALUE=DATE:20270114",
            "DTEND;VALUE=DATE:20270115",
            "RRULE:FREQ=WEEKLY;INTERVAL=2"
        ]
    );
    assert_eq!(
        event.next_after(at("2027-01-14T00:00:00Z")),
        Some(at("2027-01-28T00:00:00Z"))
    );
}

#[test]
fn times_in_each_form() {
    let start = |line: &str| event_with(line).starts_at();
    let new_york: ZonedDateTime = "2027-01-12T09:00[America/New_York]".parse().unwrap();

    assert_eq!(
        start("DTSTART:20270112T140000Z"),
        Ok(EventTime::Utc(at("2027-01-12T14:00:00Z")))
    );
    assert_eq!(
        start("DTSTART;TZID=America/New_York:20270112T090000"),
        Ok(EventTime::Zoned(new_york.clone()))
    );
    assert_eq!(
        start("DTSTART;TZID=\"Eastern Standard Time\":20270112T090000"),
        Ok(EventTime::Zoned(new_york.clone()))
    );
    assert_eq!(
        start("DTSTART;TZID=/mozilla.org/20050126_1/America/New_York:20270112T090000"),
        Ok(EventTime::Zoned(new_york))
    );
    assert_eq!(
        start("DTSTART;VALUE=DATE:20270112"),
        Ok(EventTime::Date(date(2027, 1, 12)))
    );
    assert_eq!(
        start("DTSTART:20270112"),
        Ok(EventTime::Date(date(2027, 1, 12))),
        "Apple's iCal 1.0 leaves VALUE out"
    );
}

#[test]
fn a_duration_ends_it_on_the_calendar_and_the_clock() {
    let ends = |lines: &str| event_with(lines).ends_at();

    assert_eq!(
        ends("DTSTART;TZID=Europe/London:20270327T090000\r\nDURATION:P1DT1H"),
        Ok(EventTime::Zoned(
            "2027-03-28T10:00[Europe/London]".parse().unwrap()
        )),
        "a day across the clocks going forward is a calendar day"
    );
    assert_eq!(
        ends("DTSTART:20270112T140000Z\r\nDURATION:PT90M"),
        Ok(EventTime::Utc(at("2027-01-12T15:30:00Z")))
    );
    assert_eq!(
        ends("DTSTART;VALUE=DATE:20261224\r\nDURATION:P3D"),
        Ok(EventTime::Date(date(2026, 12, 26)))
    );
    assert_eq!(
        ends("DTSTART;VALUE=DATE:20261224"),
        Ok(EventTime::Date(date(2026, 12, 24)))
    );
    assert_eq!(
        ends("DTSTART:20270112T140000Z"),
        Ok(EventTime::Utc(at("2027-01-12T14:00:00Z")))
    );
}

#[test]
fn one_weekday_by_position_is_the_nth_of_it() {
    let event = event_with("DTSTART:20270129T190000Z\r\nRRULE:FREQ=MONTHLY;BYDAY=FR;BYSETPOS=-1");
    let event = event_of(&event);

    assert_eq!(written(&event)[2], "RRULE:FREQ=MONTHLY;BYDAY=-1FR");
    assert_eq!(
        event.next_after(at("2027-01-29T19:00:00Z")),
        Some(at("2027-02-26T19:00:00Z"))
    );
}

#[test]
fn a_rule_a_repeat_cant_hold_says_so() {
    for (lines, says) in [
        (
            "DTSTART:20270112T140000Z\r\nRRULE:FREQ=HOURLY",
            "it repeats HOURLY, more often than daily",
        ),
        (
            "DTSTART:20270112T140000Z\r\nRRULE:FREQ=DAILY;BYHOUR=9,17",
            "its RRULE has BYHOUR",
        ),
        (
            "DTSTART:20270112T140000Z\r\nRRULE:FREQ=MONTHLY;BYMONTHDAY=1,15",
            "BYMONTHDAY=1,15, more than one",
        ),
        (
            "DTSTART:20270101T140000Z\r\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=1",
            "BYSETPOS=1",
        ),
        (
            "DTSTART:20270111T140000Z\r\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,SU;WKST=SU",
            "its weeks start on SU (WKST)",
        ),
        (
            "DTSTART:20270112T140000Z\r\nRRULE:FREQ=DAILY\r\nRRULE:FREQ=WEEKLY",
            "more than one RRULE",
        ),
    ] {
        let error = event_with(lines).repeat().unwrap_err();
        assert!(
            matches!(error, Error::Unsupported { .. }),
            "{lines}: {error:?}"
        );
        assert!(error.to_string().contains(says), "{lines}: {error}");
    }
    let weekdays =
        event_with("DTSTART:20270112T140000Z\r\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH;WKST=SU");
    assert!(
        weekdays.repeat().is_ok(),
        "Tuesdays and Thursdays share a week either way"
    );
}

#[test]
fn a_time_it_cant_place_says_why() {
    for (lines, says) in [
        (
            "DTSTART:20270112T090000",
            "its DTSTART has no time zone (a floating time)",
        ),
        (
            "DTSTART;TZID=Customized Time Zone:20270112T090000",
            "`Customized Time Zone`, which is neither",
        ),
    ] {
        let error = event_with(lines).starts_at().unwrap_err();
        assert!(
            matches!(error, Error::Unsupported { .. }),
            "{lines}: {error:?}"
        );
        assert!(error.to_string().contains(says), "{lines}: {error}");
    }
    for (lines, says) in [
        ("SUMMARY:No start", "its event has no DTSTART"),
        (
            "DTSTART:tomorrow",
            "its DTSTART `tomorrow` isn't a date or a time",
        ),
        ("DTSTART;VALUE=DATE:20270112T090000Z", "isn't a date"),
    ] {
        let error = event_with(lines).starts_at().unwrap_err();
        assert!(matches!(error, Error::Parse { .. }), "{lines}: {error:?}");
        assert!(error.to_string().contains(says), "{lines}: {error}");
    }
    let error = event_with("DTSTART:20270112T140000Z\r\nRRULE:FREQ=WEEKLY;INTERVAL=two")
        .repeat()
        .unwrap_err();
    assert!(error.to_string().contains("isn't a rule"), "{error}");
}

#[test]
fn a_repeat_reads_back_as_built_and_as_parsed() {
    use laravel::time::civil::Weekday;
    use laravel_calendar::{Frequency, Repeat};

    let built = Repeat::monthly()
        .every(2)
        .on_the(-1, Weekday::Friday)
        .on([Weekday::Monday])
        .times(6);
    assert_eq!(built.frequency(), Frequency::Monthly);
    assert_eq!(built.interval(), 2);
    assert_eq!(built.count(), Some(6));
    assert_eq!(built.until_at(), None);
    assert_eq!(built.days(), [(-1, Weekday::Friday), (0, Weekday::Monday)]);
    assert_eq!((built.month_day(), built.month()), (None, None));

    let until = Repeat::yearly()
        .in_month(11)
        .on_day(25)
        .until(date(2030, 1, 1));
    assert_eq!((until.month(), until.month_day()), (Some(11), Some(25)));
    assert_eq!(until.until_at(), Some(date(2030, 1, 1).into()));
    assert_eq!(until.count(), None);

    let ics = "BEGIN:VEVENT\r\nDTSTART:20261207T100000Z\r\nRRULE:FREQ=WEEKLY;INTERVAL=2;COUNT=10;BYDAY=MO,WE\r\nEND:VEVENT\r\n";
    let parsed = parse(ics)
        .expect("iCalendar")
        .repeat()
        .expect("a repeat")
        .expect("one");
    assert_eq!(parsed.frequency(), Frequency::Weekly);
    assert_eq!((parsed.interval(), parsed.count()), (2, Some(10)));
    assert_eq!(
        parsed,
        Repeat::weekly()
            .every(2)
            .times(10)
            .on([Weekday::Monday, Weekday::Wednesday])
    );
}
