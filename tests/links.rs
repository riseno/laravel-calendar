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
        .attendee("ann@example.com")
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
         &ctz=America/New_York&text=Standup&recur=RRULE%3AFREQ%3DWEEKLY%3BCOUNT%3D4%3BBYDAY%3DFR"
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
fn the_ics_link_is_the_event_as_a_file_and_no_link_names_the_attendees() {
    let event = launch();
    let link = event.links().ics().unwrap();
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
    assert_eq!(calendar.events()[0].get("SUMMARY"), Some("Launch & cake"));
    assert_eq!(calendar.get("METHOD"), None, "a file to add, not an invite");

    let links = event.links();
    for link in [
        links.google(),
        links.outlook(),
        links.office365(),
        links.yahoo(),
    ] {
        assert!(
            !link.unwrap().contains("ann%40example.com"),
            "links go on pages others read"
        );
    }
}

#[test]
fn a_link_refuses_what_a_file_would() {
    let error = Event::create("Launch").links().google().unwrap_err();
    assert!(error.to_string().contains(".starts_at(..)"), "{error}");
}
