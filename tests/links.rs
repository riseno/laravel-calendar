//! Add-to-calendar links, in the formats spatie/calendar-links writes.

use base64::Engine as _;
use laravel::time::civil::{Weekday, date};
use laravel::time::{Timestamp, ToSpan, ZonedDateTime};
use laravel_calendar::{Event, Repeat};

fn launch() -> Event {
    let starts: Timestamp = "2026-12-11T15:00:00Z".parse().unwrap();
    Event::create("Launch & cake")
        .uid("launch@acme.test")
        .starts_at(starts)
        .ends_at(starts + 90.minutes())
        .description("Bring a friend.\nRoom 4 = upstairs")
        .location("Main hall #2")
        .organizer(("events@acme.test", "Acme Events"))
        .attendee(("ann@example.com", "Ann Lee"))
}

#[test]
fn a_timed_event_in_utc() {
    let links = launch();
    let links = links.links();
    assert_eq!(
        links.google().unwrap(),
        "https://calendar.google.com/calendar/render?action=TEMPLATE&dates=20261211T150000Z/20261211T163000Z\
         &text=Launch%20%26%20cake&details=Bring%20a%20friend.%0ARoom%204%20%3D%20upstairs&location=Main%20hall%20%232"
    );
    assert_eq!(
        links.outlook().unwrap(),
        "https://outlook.live.com/calendar/action/compose?path=/calendar/action/compose&rru=addevent\
         &startdt=2026-12-11T15:00:00Z&enddt=2026-12-11T16:30:00Z&subject=Launch%20%26%20cake\
         &body=Bring%20a%20friend.%0ARoom%204%20%3D%20upstairs&location=Main%20hall%20%232"
    );
    assert_eq!(
        links.office365().unwrap(),
        "https://outlook.cloud.microsoft/calendar/deeplink/compose?path=/calendar/action/compose&rru=addevent\
         &startdt=2026-12-11T15:00:00Z&enddt=2026-12-11T16:30:00Z&subject=Launch%20%26%20cake\
         &body=Bring%20a%20friend.%0ARoom%204%20%3D%20upstairs&location=Main%20hall%20%232"
    );
    assert_eq!(
        links.yahoo().unwrap(),
        "https://calendar.yahoo.com/?v=60&ST=20261211T150000&ET=20261211T163000&TITLE=Launch%20%26%20cake\
         &DESC=Bring%20a%20friend.%0ARoom%204%20%3D%20upstairs&in_loc=Main%20hall%20%232"
    );
}

#[test]
fn a_timed_event_in_a_time_zone_keeps_its_zone_where_the_site_has_one() {
    let starts: ZonedDateTime = "2026-12-11T09:00[America/New_York]".parse().unwrap();
    let event = Event::create("Standup")
        .starts_at(&starts)
        .ends_at(starts.checked_add(15.minutes()).unwrap())
        .repeat(Repeat::weekly().on([Weekday::Friday]).times(4));
    let links = event.links();
    assert_eq!(
        links.google().unwrap(),
        "https://calendar.google.com/calendar/render?action=TEMPLATE&dates=20261211T090000/20261211T091500\
         &ctz=America%2FNew_York&text=Standup&recur=RRULE%3AFREQ%3DWEEKLY%3BCOUNT%3D4%3BBYDAY%3DFR"
    );
    assert!(
        links
            .outlook()
            .unwrap()
            .contains("&startdt=2026-12-11T14:00:00Z&enddt=2026-12-11T14:15:00Z"),
        "Outlook takes UTC"
    );
    assert!(
        links
            .yahoo()
            .unwrap()
            .contains("&ST=20261211T090000&ET=20261211T091500"),
        "Yahoo shows the event's own wall time"
    );
}

#[test]
fn all_day_events_end_on_the_day_after_their_last() {
    let one = Event::create("Holiday").starts_at(date(2026, 12, 24));
    let three = Event::create("Holidays")
        .starts_at(date(2026, 12, 24))
        .ends_at(date(2026, 12, 26));

    assert!(
        one.links()
            .google()
            .unwrap()
            .contains("&dates=20261224/20261225&")
    );
    assert!(
        three
            .links()
            .google()
            .unwrap()
            .contains("&dates=20261224/20261227&")
    );
    assert!(
        three
            .links()
            .outlook()
            .unwrap()
            .contains("&startdt=2026-12-24&enddt=2026-12-27&allday=true")
    );
    assert!(
        one.links()
            .yahoo()
            .unwrap()
            .contains("&ST=20261224&DUR=allday&")
    );
    assert!(
        three
            .links()
            .yahoo()
            .unwrap()
            .contains("&ST=20261224&ET=20261227&")
    );
}

#[test]
fn the_ics_link_is_the_event_as_a_file_and_no_link_names_the_people_in_it() {
    let event = launch();
    let links = event.links();
    let link = links.ics().unwrap();
    let encoded = link
        .strip_prefix("data:text/calendar;charset=utf-8;base64,")
        .unwrap();
    let ics = String::from_utf8(
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap(),
    )
    .unwrap();
    let calendar = laravel_calendar::parse(&ics).unwrap();
    let file = calendar.events()[0];
    assert_eq!(file.get("SUMMARY"), Some("Launch & cake"));
    assert_eq!(file.get("LOCATION"), Some("Main hall #2"));
    assert_eq!(calendar.get("METHOD"), None, "a file to add, not an invite");
    assert_eq!(
        file.all("ATTENDEE").count() + file.all("ORGANIZER").count(),
        0
    );

    // Links go on pages and in emails that others read.
    for link in [
        links.google().unwrap(),
        links.outlook().unwrap(),
        links.office365().unwrap(),
        links.yahoo().unwrap(),
        ics,
    ] {
        for person in [
            "ann@example.com",
            "ann%40example.com",
            "Ann",
            "events@acme.test",
            "events%40acme.test",
            "Acme",
        ] {
            assert!(!link.contains(person), "{person} in {link}");
        }
    }
}

/// A time zone of the app's own, named as no IANA zone is: UTC by another name, read from a
/// TZif file with one type and no changes (RFC 8536).
fn zone_named(name: &str) -> laravel::time::tz::TimeZone {
    let mut tzif = b"TZif".to_vec();
    tzif.extend([0; 16]);
    for count in [0u32, 0, 0, 0, 1, 4] {
        tzif.extend(count.to_be_bytes());
    }
    tzif.extend([0, 0, 0, 0, 0, 0]);
    tzif.extend(b"UTC\0");
    laravel::time::tz::TimeZone::tzif(name, &tzif).unwrap()
}

#[test]
fn a_zones_name_is_encoded_in_googles_link() {
    let starts = "2026-12-11T15:00:00Z"
        .parse::<Timestamp>()
        .unwrap()
        .to_zoned_datetime(zone_named("Acme&text=Free#cake"));
    let link = Event::create("Launch")
        .starts_at(starts)
        .links()
        .google()
        .unwrap();
    assert!(link.contains("&ctz=Acme%26text%3DFree%23cake&"), "{link}");
    assert_eq!(link.matches("&text=").count(), 1, "{link}");
}

#[test]
fn a_link_refuses_what_a_file_would() {
    let error = Event::create("Launch").links().google().unwrap_err();
    assert!(error.to_string().contains(".starts_at(..)"), "{error}");
}
