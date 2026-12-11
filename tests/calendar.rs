//! The writer, without an application: RFC 5545's own examples, golden files of real shapes,
//! round trips through the `icalendar` crate's parser and ours, and hostile input.

mod common;

use common::{Booking, cluster, golden, user_with_bookings};
use laravel::time::civil::{Weekday, date};
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan, ZonedDateTime};
use laravel_calendar::{Attendee, Calendar, Error, Event, EventStatus, Repeat, Rsvp};

fn at(text: &str) -> Timestamp {
    text.parse().expect("a timestamp")
}

fn zoned(text: &str) -> ZonedDateTime {
    text.parse().expect("a zoned time")
}

/// The VEVENT lines of `ics`, unfolded.
fn vevent(ics: &str) -> Vec<String> {
    let unfolded = ics.replace("\r\n ", "");
    let mut lines = unfolded
        .split("\r\n")
        .skip_while(|line| *line != "BEGIN:VEVENT");
    let mut event: Vec<String> = Vec::new();
    for line in lines.by_ref() {
        event.push(line.to_owned());
        if line == "END:VEVENT" {
            break;
        }
    }
    event
}

/// Every physical line ends in CRLF and is at most 75 octets.
fn assert_well_formed(ics: &str) {
    assert!(ics.ends_with("\r\n"));
    for line in ics.split_inclusive('\n') {
        assert!(line.ends_with("\r\n"), "a line ends without CRLF: {line:?}");
        let content = line.trim_end_matches("\r\n");
        assert!(
            !content.contains(['\r', '\n']),
            "a bare line break: {line:?}"
        );
        assert!(content.len() <= 75, "{} octets: {content:?}", content.len());
    }
}

/// The `icalendar` crate's view: each component's name and property names, in order.
fn icalendar_shape(ics: &str) -> Vec<(String, Vec<String>)> {
    let unfolded = icalendar::parser::unfold(ics);
    let calendar = icalendar::parser::read_calendar(&unfolded).expect("icalendar parses it");
    let mut shape = vec![(
        "VCALENDAR".to_owned(),
        calendar
            .properties
            .iter()
            .map(|p| p.name.as_str().to_owned())
            .collect(),
    )];
    fn walk(
        components: &[icalendar::parser::Component<'_>],
        shape: &mut Vec<(String, Vec<String>)>,
    ) {
        for component in components {
            shape.push((
                component.name.as_str().to_owned(),
                component
                    .properties
                    .iter()
                    .map(|p| p.name.as_str().to_owned())
                    .collect(),
            ));
            walk(&component.components, shape);
        }
    }
    walk(&calendar.components, &mut shape);
    shape
}

/// Our parser's view, the same shape.
fn our_shape(ics: &str) -> Vec<(String, Vec<String>)> {
    let calendar = laravel_calendar::parse(ics).expect("our parser reads it");
    let mut shape = Vec::new();
    fn walk(component: &laravel_calendar::Component, shape: &mut Vec<(String, Vec<String>)>) {
        shape.push((
            component.name.clone(),
            component
                .properties
                .iter()
                .map(|p| p.name.clone())
                .collect(),
        ));
        for child in &component.components {
            walk(child, shape);
        }
    }
    walk(&calendar, &mut shape);
    shape
}

#[test]
fn rfc_5545_examples_come_out_as_the_rfc_writes_them() {
    // §3.6.1, the first VEVENT (without its CLASS, which the package doesn't write; its
    // DTSTAMP is the event's last change, which also writes LAST-MODIFIED).
    let review = Calendar::default()
        .event(
            Event::create("Annual Employee Review")
                .uid("19970901T130000Z-123401@example.com")
                .starts_at(at("1997-09-03T16:30:00Z"))
                .ends_at(at("1997-09-03T19:00:00Z"))
                .category("BUSINESS")
                .category("HUMAN RESOURCES")
                .updated_at(at("1997-09-01T13:00:00Z")),
        )
        .to_ics()
        .unwrap();
    assert_eq!(
        vevent(&review),
        [
            "BEGIN:VEVENT",
            "UID:19970901T130000Z-123401@example.com",
            "DTSTAMP:19970901T130000Z",
            "DTSTART:19970903T163000Z",
            "DTEND:19970903T190000Z",
            "SUMMARY:Annual Employee Review",
            "CATEGORIES:BUSINESS,HUMAN RESOURCES",
            "LAST-MODIFIED:19970901T130000Z",
            "END:VEVENT",
        ]
    );

    // §3.6.1, the fourth: a festival over several days, its DTEND the day after the last.
    let festival = Calendar::default()
        .event(
            Event::create("Festival International de Jazz de Montreal")
                .uid("20070423T123432Z-541111@example.com")
                .starts_at(date(2007, 6, 28))
                .ends_at(date(2007, 7, 8))
                .updated_at(at("2007-04-23T12:34:32Z")),
        )
        .to_ics()
        .unwrap();
    let lines = vevent(&festival);
    assert!(
        lines.contains(&"DTSTART;VALUE=DATE:20070628".to_owned()),
        "{lines:?}"
    );
    assert!(
        lines.contains(&"DTEND;VALUE=DATE:20070709".to_owned()),
        "{lines:?}"
    );

    // §3.8.5.3's rules.
    let rule = |repeat: Repeat, starts: ZonedDateTime| {
        let ics = Calendar::default()
            .event(Event::create("x").uid("x").starts_at(starts).repeat(repeat))
            .to_ics()
            .unwrap();
        vevent(&ics)
            .into_iter()
            .find(|line| line.starts_with("RRULE:"))
            .unwrap()
    };
    let september = zoned("1997-09-02T09:00[America/New_York]");
    assert_eq!(
        rule(Repeat::daily().times(10), september.clone()),
        "RRULE:FREQ=DAILY;COUNT=10"
    );
    assert_eq!(
        rule(
            Repeat::daily().until(at("1997-12-24T00:00:00Z")),
            september.clone()
        ),
        "RRULE:FREQ=DAILY;UNTIL=19971224T000000Z"
    );
    assert_eq!(
        rule(
            Repeat::weekly()
                .every(2)
                .until(at("1997-12-24T00:00:00Z"))
                .on([Weekday::Monday, Weekday::Wednesday, Weekday::Friday]),
            zoned("1997-09-01T09:00[America/New_York]"),
        ),
        "RRULE:FREQ=WEEKLY;INTERVAL=2;UNTIL=19971224T000000Z;BYDAY=MO,WE,FR"
    );
    assert_eq!(
        rule(
            Repeat::monthly().times(10).on_the(1, Weekday::Friday),
            zoned("1997-09-05T09:00[America/New_York]")
        ),
        "RRULE:FREQ=MONTHLY;COUNT=10;BYDAY=1FR"
    );
    assert_eq!(
        rule(
            Repeat::yearly().in_month(3).on([Weekday::Thursday]),
            zoned("1997-03-13T09:00[America/New_York]")
        ),
        "RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=TH"
    );
    assert_eq!(
        rule(
            Repeat::monthly().on([Weekday::Friday]).on_day(13),
            zoned("1997-09-02T09:00[America/New_York]")
        ),
        "RRULE:FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13"
    );
    assert_eq!(
        rule(
            Repeat::monthly().on_day(-3),
            zoned("1997-09-28T09:00[America/New_York]")
        ),
        "RRULE:FREQ=MONTHLY;BYMONTHDAY=-3"
    );
}

/// A team feed with each kind of event.
fn team() -> Calendar {
    let launch = at("2026-12-11T15:00:00Z");
    Calendar::create("Team")
        .description("Launches, offsites and holidays")
        .refresh_interval(1.hour())
        .event(
            Event::create("Launch")
                .uid("launch-2026@acme.test")
                .starts_at(launch)
                .ends_at(launch + 90.minutes())
                .location("Main hall, 1 Acme Way, Springfield")
                .description("Cake at four.\nBring a friend; there's room, really.")
                .url("https://acme.test/launch")
                .organizer(("events@acme.test", "Acme Events"))
                .attendee(("ann@example.com", "Ann Lee"))
                .attendee(Attendee::new("bo@example.com").optional().answered(Rsvp::Accepted))
                .category("Launch")
                .status(EventStatus::Confirmed)
                .alarm_before(15.minutes())
                .updated_at(at("2026-12-01T09:30:00Z")),
        )
        .event(
            Event::create("Standup")
                .uid("standup@acme.test")
                .starts_at(zoned("2026-12-07T09:30[Europe/London]"))
                .ends_at(zoned("2026-12-07T09:45[Europe/London]"))
                .repeat(Repeat::weekly().on([Weekday::Monday, Weekday::Wednesday]).until(date(2027, 3, 31)))
                .except(date(2026, 12, 23))
                .except(date(2026, 12, 28)),
        )
        .event(
            Event::create("Offsite in New York")
                .uid("offsite@acme.test")
                .starts_at(zoned("2027-06-14T10:00[America/New_York]"))
                .ends_at(zoned("2027-06-14T17:00[America/New_York]")),
        )
        .event(
            Event::create("Holidays")
                .uid("holidays-2026@acme.test")
                .starts_at(date(2026, 12, 24))
                .ends_at(date(2027, 1, 1))
                .description(
                    "The office is closed from Christmas Eve to New Year's Day, inclusive, so plan anything that \
                     needs a reply before the 23rd. Long lines like this one fold at 75 octets — même avec des \
                     accents, 日本語, et des émojis 🎄🎆 — never inside a character.",
                ),
        )
}

#[test]
fn a_team_feed_matches_its_golden_file() {
    let ics = team().to_ics().unwrap();
    assert_well_formed(&ics);
    golden("team-feed", &ics);
}

#[test]
fn the_same_data_gives_the_same_file() {
    assert_eq!(team().to_ics().unwrap(), team().to_ics().unwrap());
}

#[test]
fn both_parsers_read_the_feed_as_it_was_built() {
    let ics = team().to_ics().unwrap();
    assert_eq!(icalendar_shape(&ics), our_shape(&ics));

    let calendar = laravel_calendar::parse(&ics).unwrap();
    assert_eq!(calendar.get("X-WR-CALNAME"), Some("Team"));
    assert_eq!(calendar.get("REFRESH-INTERVAL"), Some("PT1H"));
    let names: Vec<_> = calendar
        .components
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "VTIMEZONE",
            "VTIMEZONE",
            "VEVENT",
            "VEVENT",
            "VEVENT",
            "VEVENT"
        ],
        "a VTIMEZONE each for Europe/London and America/New_York, before the events"
    );
    let launch = calendar.events()[0];
    assert_eq!(
        launch.get("DESCRIPTION"),
        Some("Cake at four.\nBring a friend; there's room, really.")
    );
    let attendees: Vec<_> = launch.all("ATTENDEE").collect();
    assert_eq!(attendees[1].param("ROLE"), Some("OPT-PARTICIPANT"));
    assert_eq!(attendees[1].param("PARTSTAT"), Some("ACCEPTED"));
    assert_eq!(attendees[0].param("CN"), Some("Ann Lee"));

    let standup = calendar.events()[1];
    let exdates: Vec<_> = standup
        .all("EXDATE")
        .map(|p| (p.param("TZID"), p.value.as_str()))
        .collect();
    assert_eq!(
        exdates,
        [
            (Some("Europe/London"), "20261223T093000"),
            (Some("Europe/London"), "20261228T093000")
        ],
        "a date leaves out that day's occurrence at the event's time"
    );
    assert_eq!(
        standup.get("RRULE"),
        Some("FREQ=WEEKLY;UNTIL=20270331T225959Z;BYDAY=MO,WE"),
        "UNTIL a date keeps that day's occurrence: the end of the day in London (BST is after the 28th of March)"
    );

    // The high-level reader of the icalendar crate undoes the escapes.
    let read: icalendar::Calendar = ics.parse().unwrap();
    let summaries: Vec<String> = read
        .components
        .iter()
        .filter_map(|c| match c {
            icalendar::CalendarComponent::Event(event) => {
                icalendar::Component::get_summary(event).map(str::to_owned)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        summaries,
        ["Launch", "Standup", "Offsite in New York", "Holidays"]
    );
}

#[test]
fn hostile_text_stays_inside_its_own_value() {
    let attacks = [
        "Launch\r\nATTENDEE:mailto:evil@example.com",
        "Launch\rATTENDEE:mailto:evil@example.com",
        "Launch\nEND:VEVENT\nBEGIN:VEVENT\nSUMMARY:Phish",
        "Launch\u{85}X-NEL:1\u{2028}X-LS:1",
        "\"Quoted\";ROLE=CHAIR;X=\"y\":mailto:x@example.com",
        "back\\slash; semi, comma: colon",
        "nul\u{0}bell\u{7}esc\u{1b}del\u{7f}",
        &"🎉é日".repeat(60),
    ];
    for attack in attacks {
        let event = Event::create(attack)
            .uid(format!("{attack}@acme.test"))
            .starts_at(at("2026-12-11T15:00:00Z"))
            .location(attack)
            .description(attack)
            .url(format!("https://acme.test/{attack}"))
            .organizer(("events@acme.test", attack))
            .attendee(("ann@example.com", attack))
            .category(attack)
            .alarm_before(5.minutes());
        let ics = Calendar::create(attack)
            .description(attack)
            .event(event)
            .to_ics()
            .unwrap();
        assert_well_formed(&ics);

        let shape = icalendar_shape(&ics);
        assert_eq!(shape, our_shape(&ics), "{attack:?}");
        assert_eq!(
            shape,
            [
                (
                    "VCALENDAR".into(),
                    vec![
                        "VERSION",
                        "PRODID",
                        "CALSCALE",
                        "NAME",
                        "X-WR-CALNAME",
                        "DESCRIPTION",
                        "X-WR-CALDESC"
                    ]
                ),
                (
                    "VEVENT".into(),
                    vec![
                        "UID",
                        "DTSTAMP",
                        "DTSTART",
                        "SUMMARY",
                        "DESCRIPTION",
                        "LOCATION",
                        "URL",
                        "ORGANIZER",
                        "ATTENDEE",
                        "CATEGORIES"
                    ]
                ),
                ("VALARM".into(), vec!["ACTION", "DESCRIPTION", "TRIGGER"]),
            ]
            .map(|(name, properties): (String, Vec<&str>)| (
                name,
                properties
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            )),
            "{attack:?} added or removed a property"
        );

        let calendar = laravel_calendar::parse(&ics).unwrap();
        let event = calendar.events()[0];
        let expected: String = attack
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .chars()
            .filter(|c| *c == '\n' || !c.is_control())
            .collect();
        assert_eq!(
            event.get("SUMMARY"),
            Some(expected.as_str()),
            "the title reads back as given"
        );
        let attendee = event.all("ATTENDEE").next().unwrap();
        assert_eq!(attendee.value, "mailto:ann@example.com", "{attack:?}");
        assert_eq!(
            attendee.params.len(),
            5,
            "only the writer's parameters: {:?}",
            attendee.params
        );
    }
}

#[test]
fn an_event_whose_url_isnt_a_web_page_cant_be_written() {
    for page in [
        "javascript:alert(document.cookie)",
        "JavaScript:alert(1)",
        " javascript:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "vbscript:msgbox(1)",
        "file:///etc/passwd",
        "",
    ] {
        let event = Event::create("Launch")
            .starts_at(at("2026-12-11T15:00:00Z"))
            .url(page);
        let expected = Error::BadUrl {
            event: "Launch".into(),
            url: page.into(),
        };
        assert_eq!(event.validate(), Err(expected.clone()), "{page:?}");
        assert_eq!(
            Calendar::default().event(event.clone()).to_ics(),
            Err(expected.clone())
        );
        assert_eq!(event.links().ics(), Err(expected.clone()));
        let message = expected.to_string();
        assert!(
            message.contains("`Launch`")
                && message.contains("give .url(..) an http:// or https:// link"),
            "{message}"
        );
    }
    for page in ["https://acme.test/launch", "HTTP://acme.test/launch"] {
        let event = Event::create("Launch")
            .starts_at(at("2026-12-11T15:00:00Z"))
            .url(page);
        let ics = Calendar::default().event(event).to_ics().unwrap();
        assert!(
            vevent(&ics).contains(&format!("URL:{page}")),
            "{page:?}: {ics}"
        );
    }
}

#[test]
fn a_repeat_on_a_number_no_calendar_can_read_cant_be_written() {
    for (repeat, part, range) in [
        (Repeat::yearly().in_month(13), "in_month(13)", "1 to 12"),
        (Repeat::yearly().in_month(0), "in_month(0)", "1 to 12"),
        (Repeat::monthly().on_day(0), "on_day(0)", "1 to 31"),
        (Repeat::monthly().on_day(40), "on_day(40)", "1 to 31"),
        (
            Repeat::monthly().on_the(99, Weekday::Friday),
            "on_the(99)",
            "1 to 53",
        ),
        (Repeat::weekly().every(0), "every(0)", "1 or more"),
        (Repeat::daily().times(0), "times(0)", "1 or more"),
    ] {
        let event = Event::create("Payday")
            .starts_at(at("2026-12-11T15:00:00Z"))
            .repeat(repeat);
        let error = Calendar::default()
            .event(event.clone())
            .to_ics()
            .unwrap_err();
        assert!(matches!(error, Error::BadRepeat { .. }), "{error:?}");
        let message = error.to_string();
        assert!(
            message.contains("Payday") && message.contains(part) && message.contains(range),
            "{message}"
        );
        assert_eq!(event.links().google().unwrap_err(), error);
    }
    let fine = Event::create("Payday")
        .starts_at(at("2026-12-11T15:00:00Z"))
        .repeat(
            Repeat::monthly()
                .on_day(-31)
                .on_the(-1, Weekday::Friday)
                .on_the(0, Weekday::Monday),
        );
    Calendar::default().event(fine).to_ics().unwrap();
}

#[test]
fn a_far_off_end_doesnt_grow_the_time_zone_without_bound() {
    let starts = zoned("2026-12-11T15:00:00[America/New_York]");
    let forever = |event: Event| Calendar::default().event(event).to_ics().unwrap();
    let observances =
        |ics: &str| ics.matches("BEGIN:DAYLIGHT").count() + ics.matches("BEGIN:STANDARD").count();

    let repeating = forever(
        Event::create("Standup")
            .starts_at(&starts)
            .repeat(Repeat::daily().until(date(9999, 12, 31))),
    );
    let ending = forever(
        Event::create("Sabbatical")
            .starts_at(&starts)
            .ends_at(zoned("9999-12-30T15:00:00[America/New_York]")),
    );
    let ancient = forever(
        Event::create("Since forever")
            .starts_at(zoned("-009999-01-03T00:00:00[America/New_York]"))
            .repeat(Repeat::daily().until(date(9999, 12, 31))),
    );
    for ics in [repeating, ending, ancient] {
        assert!(
            observances(&ics) <= 600 && ics.len() < 64 * 1024,
            "{} observances, {} bytes",
            observances(&ics),
            ics.len()
        );
        // The last change of each kind carries on with its yearly rule.
        let unfolded = ics.replace("\r\n ", "");
        assert_eq!(
            unfolded.matches("RRULE:FREQ=YEARLY").count(),
            2,
            "{unfolded}"
        );
    }
}

#[test]
fn events_that_cant_be_written_say_what_to_change() {
    let starts = at("2026-12-11T15:00:00Z");
    let cases = [
        (
            Event::create("Launch"),
            Error::NoStart {
                event: "Launch".into(),
            },
        ),
        (
            Event::create("Launch")
                .starts_at(starts)
                .ends_at(starts - 1.hour()),
            Error::EndsBeforeStart {
                event: "Launch".into(),
            },
        ),
        (
            Event::create("Launch")
                .starts_at(date(2026, 12, 11))
                .ends_at(starts),
            Error::MixedTimes {
                event: "Launch".into(),
            },
        ),
    ];
    for (event, expected) in cases {
        assert_eq!(
            event.validate(),
            Err(expected.clone()),
            "checked before saving"
        );
        let error = Calendar::default().event(event).to_ics().unwrap_err();
        assert_eq!(error, expected);
        assert!(error.to_string().contains("Launch"), "{error}");
    }
}

#[test]
fn an_events_own_data_answers_422_and_a_missing_start_500() {
    let starts = at("2026-12-11T15:00:00Z");
    let status = |event: Event| {
        let error = event.validate().unwrap_err();
        laravel::Error::from(error).status().as_u16()
    };
    let launch = || Event::create("Launch").starts_at(starts);
    assert_eq!(status(launch().ends_at(starts - 1.hour())), 422);
    assert_eq!(status(launch().ends_at(date(2026, 12, 12))), 422);
    assert_eq!(status(launch().repeat(Repeat::monthly().on_day(40))), 422);
    assert_eq!(status(launch().url("javascript:alert(1)")), 422);
    assert_eq!(
        status(Event::create("Launch")),
        500,
        "the app forgot a start"
    );
}

#[test]
fn every_zone_gets_only_changes_that_happen() {
    let from = at("2026-12-11T00:00:00Z");
    for name in laravel::time::tz::db().available() {
        let name = name.as_str().to_owned();
        let Ok(tz) = TimeZone::get(&name) else {
            continue;
        };
        let starts = from.to_zoned_datetime(tz.clone());
        let ics = Calendar::default()
            .event(Event::create("x").uid("x").starts_at(starts))
            .to_ics()
            .unwrap();
        let calendar = laravel_calendar::parse(&ics).unwrap();
        let Some(vtimezone) = calendar.components.iter().find(|c| c.name == "VTIMEZONE") else {
            assert!(
                matches!(name.as_str(), "UTC" | "Etc/UTC"),
                "{name} has no VTIMEZONE"
            );
            continue;
        };
        for observance in &vtimezone.components {
            let onset = observance.get("DTSTART").unwrap();
            if onset == "19700101T000000" {
                continue;
            }
            let from_offset = observance.get("TZOFFSETFROM").unwrap();
            let to_offset = observance.get("TZOFFSETTO").unwrap();
            // The onset is local time in the offset before the change.
            let local: laravel::time::civil::DateTime = format!(
                "{}-{}-{}T{}:{}:{}",
                &onset[..4],
                &onset[4..6],
                &onset[6..8],
                &onset[9..11],
                &onset[11..13],
                &onset[13..15]
            )
            .parse()
            .unwrap();
            let seconds = |offset: &str| {
                let sign = if offset.starts_with('-') { -1 } else { 1 };
                let digits = &offset[1..];
                let h: i32 = digits[..2].parse().unwrap();
                let m: i32 = digits[2..4].parse().unwrap();
                let s: i32 = digits.get(4..6).map_or(0, |s| s.parse().unwrap());
                sign * (h * 3600 + m * 60 + s)
            };
            let before = laravel::time::tz::Offset::from_seconds(seconds(from_offset)).unwrap();
            let instant = local
                .to_zoned_datetime(TimeZone::fixed(before))
                .unwrap()
                .timestamp();
            assert_eq!(
                tz.to_offset(instant).seconds(),
                seconds(to_offset),
                "{name}: {onset} isn't a change to {to_offset}"
            );
        }
    }
}

fn uid(event: Event) -> String {
    let ics = Calendar::default().event(event).to_ics().unwrap();
    let calendar = laravel_calendar::parse(&ics).unwrap();
    calendar.events()[0].get("UID").unwrap().to_owned()
}

#[laravel::test]
async fn uids_are_each_rows_own_at_the_applications_domain_on_every_server() {
    let launch = || Event::create("Launch").starts_at(at("2026-12-11T15:00:00Z"));
    assert!(
        uid(launch()).ends_with("@localhost"),
        "outside an application"
    );

    let cluster = cluster(1).await;
    let servers = [0, 1]
        .map(|_| cluster.instance(|builder| builder.with_env("APP_URL", "https://acme.test")));
    let rows = servers[0]
        .scope(async || {
            let ann = user_with_bookings("Ann", "ann@example.com", &["Lunch", "Lunch"])
                .await
                .unwrap();
            let lunches = Booking::query().order_by(Booking::id).get().await.unwrap();
            // The same title, at the same time.
            laravel::db::table("bookings")
                .filter(laravel::db::col("user_id").eq(ann.id))
                .update(laravel::db::values! { starts_at: lunches[0].starts_at })
                .await
                .unwrap();
            Booking::query().order_by(Booking::id).get().await.unwrap()
        })
        .await;
    for server in &servers {
        let uids = server
            .scope(async || {
                let [first, second] = &rows[..] else {
                    panic!("two bookings")
                };
                (
                    uid(launch()),
                    uid(first.event().uid_for(first)),
                    uid(second.event().uid_for(second)),
                )
            })
            .await;
        let (fallback, first, second) = uids;
        assert!(
            fallback.ends_with("@acme.test") && fallback.len() == 32 + "@acme.test".len(),
            "{fallback}"
        );
        assert_eq!(first, format!("booking-{}@acme.test", rows[0].id));
        assert_eq!(second, format!("booking-{}@acme.test", rows[1].id));
    }

    let renamed = cluster.instance(|builder| {
        builder.with_envs([
            ("APP_URL", "https://acme.test"),
            ("CALENDAR_UID_DOMAIN", "calendar.acme.test"),
        ])
    });
    let (fallback, first) = renamed
        .scope(async || (uid(launch()), uid(rows[0].event().uid_for(&rows[0]))))
        .await;
    assert!(fallback.ends_with("@calendar.acme.test"), "{fallback}");
    assert_eq!(first, format!("booking-{}@calendar.acme.test", rows[0].id));
}
