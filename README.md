# laravel-calendar

Calendars for [Laravel Rust](https://github.com/laravel/rust-framework): iCalendar feeds that
people subscribe to, private feed links per user, email invites that Gmail, Outlook and Apple Mail
offer to accept, with updates and cancellations, and add-to-calendar links for Google, Outlook.com,
Microsoft 365, Yahoo and `.ics`. With the `ticketing` feature, laravel-ticketing's events and
tickets too, and with `organization`, private feeds inside laravel-organization's organizations.

## At a glance

```rust,no_run
# use laravel::prelude::*;
# use laravel::time::{Timestamp, ToSpan};
# use laravel_calendar::*;
# #[laravel::model::model] pub struct User { pub id: i64, pub email: String }
# #[laravel::model::model] pub struct Booking { pub id: i64, pub title: String, pub starts_at: Timestamp }
# impl CalendarFeed for User { async fn calendar_feed(&self) -> laravel::Result<Calendar> { unimplemented!() } }
# mod calendars { pub async fn team() -> laravel::Result<laravel_calendar::Calendar> { unimplemented!() } }
# async fn example(providers: &mut laravel::foundation::Providers, route: &mut Router, user: User, booking: Booking) -> laravel::Result<()> {
// Register the provider (src/app.rs)
providers.add(CalendarServiceProvider::new().feed::<User>());

// An event, from a row of yours
let launch = Event::create(&booking.title)
    .uid_for(&booking)                     // booking-42@acme.test
    .starts_at(booking.starts_at)
    .ends_at(booking.starts_at + 1.hour())
    .attendee(user.email.as_str())
    .alarm_before(15.minutes());

// Add-to-calendar links: also outlook(), office365(), yahoo() and ics()
let google = launch.links().google()?;

// Email the invite, then an update or a cancellation
laravel::mail::queue(Invite::request(&launch).await?).await?;
laravel::mail::queue(Invite::cancel(&launch).await?).await?;

// Serve a feed from a handler that returns a Calendar (src/routes/web.rs)
route.calendar("/calendars/team.ics", calendars::team);

// Give each user a private feed: url.webcal(), url.https()
let url = user.calendar_feed_url().await?;
# Ok(()) }
```

Every type, method, table and message is in the [reference](docs/api.md).

## Contents

- [Install](#install)
- [Build an event](#build-an-event)
- [When it next starts](#when-it-next-starts)
- [Add-to-calendar links](#add-to-calendar-links)
- [Email an invite](#email-an-invite)
- [Serve a feed](#serve-a-feed)
- [Give each user a private feed](#give-each-user-a-private-feed)
- [A feed per team or home in an organization](#a-feed-per-team-or-home-in-an-organization)
- [Read the answers](#read-the-answers)
- [Read an invite](#read-an-invite)
- [Tickets from laravel-ticketing](#tickets-from-laravel-ticketing)
- [Test your app](#test-your-app)
- [How calendars show it](#how-calendars-show-it)
- [Not supported yet](#not-supported-yet)
- [Testing the crate](#testing-the-crate)

## Install

```toml
[dependencies]
laravel-calendar = "0.4"
# laravel-calendar = { version = "0.4", features = ["ticketing"] }      # with laravel-ticketing 0.5
# laravel-calendar = { version = "0.4", features = ["organization"] }   # with laravel-organization 0.6
```

laravel-calendar 0.4 is for laravel-rust 0.7; 0.3 is for laravel-rust 0.5, 0.2 for laravel-rust 0.4 and 0.1 for
laravel-rust 0.3.

```rust,no_run
# use laravel::Application;
// src/app.rs
Application::configure().with_providers(|providers| {
    providers.add(laravel_calendar::CalendarServiceProvider::new());
});
```

Then `cargo run -- migrate`: the package keeps two tables, `calendar_feed_tokens` and
`calendar_sequences`. It needs Laravel Rust 0.7 with a database (SQLite, PostgreSQL or MySQL), an
`APP_KEY`, and `APP_URL` set to the public URL, as links in email and feeds use it: in production,
the application doesn't start without one.

## Build an event

```rust
use laravel::time::civil::{Weekday, date};
use laravel::time::{Timestamp, ToSpan, ZonedDateTime};
use laravel_calendar::{Attendee, Calendar, Event, Repeat};

let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
let ten_in_london: ZonedDateTime = "2026-12-07T10:00[Europe/London]".parse()?;

let calendar = Calendar::create("Team")
    .event(
        Event::create("Launch")
            .uid("launch-2026@acme.test")
            .starts_at(starts)                    // a Timestamp is written in UTC
            .ends_at(starts + 90.minutes())
            .location("Main hall")
            .description("Cake at four.")
            .url("https://acme.test/launch")
            .organizer(("events@acme.test", "Acme Events"))
            .attendee(("ann@example.com", "Ann Lee"))
            .attendee(Attendee::new("bo@example.com").optional())
            .category("Launch")
            .alarm_before(15.minutes()),
    )
    .event(
        Event::create("Standup")
            .uid("standup@acme.test")
            .starts_at(ten_in_london)             // a ZonedDateTime keeps its zone: TZID and VTIMEZONE
            .repeat(Repeat::weekly().on([Weekday::Monday, Weekday::Wednesday]).until(date(2027, 3, 31)))
            .except(date(2026, 12, 23)),          // that day's occurrence is left out
    )
    .event(
        Event::create("Holidays")
            .uid("holidays-2026@acme.test")
            .starts_at(date(2026, 12, 24))        // dates make it all day
            .ends_at(date(2027, 1, 1)),           // the last day, inclusive
    );

let ics: String = calendar.to_ics()?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

- **`uid`** is the event's identity in everyone's calendar and must never change. For a row of
  yours, `.uid_for(&booking)` gives `booking-42@acme.test`: its morph name and key at
  `CALENDAR_UID_DOMAIN`, or else `APP_URL`'s host. Set the domain once, as a calendar keeps an
  event whose uid changed as a copy that no update or cancellation reaches. Invites need a uid;
  feeds and links work without one, with a hash of the title and start.
- **Times**: a `Timestamp` is written in UTC, a `ZonedDateTime` with its IANA zone (and a
  `VTIMEZONE` for Outlook), a `civil::Date` as a whole day. With dates, `ends_at` is the last day.
- **Repeats**: `Repeat::daily()`, `weekly()`, `monthly()`, `yearly()`, with `.every(2)`,
  `.times(10)` or `.until(..)`, `.on([..])`, `.on_the(-1, Weekday::Friday)`, `.on_day(15)` and
  `.in_month(3)`; `.except(..)` leaves an occurrence out. A `Repeat` reads back with
  `frequency()`, `interval()`, `count()`, `until_at()`, `days()`, `month_day()` and `month()`, such as
  one from `component.repeat()?`:

  ```rust
  # use laravel_calendar::{Frequency, Repeat};
  let repeat = Repeat::weekly().every(2).times(10);
  assert_eq!((repeat.frequency(), repeat.interval(), repeat.count()), (Frequency::Weekly, 2, Some(10)));
  ```
- **Text** is escaped and folded as RFC 5545 says, so a title can hold any characters: a line break
  in it stays in its value and can't start another property.
- **Errors** name the event and what to change: an event without a start, one that ends before it
  starts, one that starts on a date and ends at a time, a repeat on a number no calendar reads, or
  a URL that isn't a web page. `event.validate()?` checks one from a form before you save it, and
  answers 422.

## When it next starts

For reminders: `next_after(now)` is when the event next starts, and `occurrences_after(now)` is
each start after it.

```rust
use laravel::time::civil::{Weekday, date};
use laravel::time::{Timestamp, ZonedDateTime};
use laravel_calendar::{Event, Repeat};

let nine_in_london: ZonedDateTime = "2026-12-07T09:00[Europe/London]".parse()?;
let standup = Event::create("Standup")
    .starts_at(&nine_in_london)
    .repeat(Repeat::weekly().on([Weekday::Monday, Weekday::Thursday]))
    .except(date(2026, 12, 28));

let now: Timestamp = "2026-12-24T12:00:00Z".parse()?;
assert_eq!(standup.next_after(now), Some("2026-12-31T09:00:00Z".parse()?));   // the 28th is left out
let next_four: Vec<Timestamp> = standup.occurrences_after(now).take(4).collect();
# Ok::<(), Box<dyn std::error::Error>>(())
```

- A zoned event keeps its time on the clock: 09:00 in London is 09:00 GMT in winter and 09:00 BST
  in summer. A time the clocks skip, such as 01:30 on the morning they go forward, is read with
  the offset from before the change, as RFC 5545 reads it: that day's occurrence is at 02:30 BST.
  A time that happens twice when they go back is the first one.
- The start is the first occurrence. `.times(n)` counts the `.except(..)` days too, and days that
  don't exist are skipped: monthly from the 31st skips shorter months, yearly from February 29
  waits for a leap year.
- `None` once the repeat is over (`.times(..)` or `.until(..)`), for a one-off that has started,
  and for an event that `validate()` refuses. A repeat that started years ago starts near `now`.
- An all-day event's days start at midnight UTC, as a date has no zone. Give them the family's
  with `.all_day_in(zone)`, and they start at midnight there, as its clocks go:

  ```rust
  # use laravel::time::civil::date;
  # use laravel::time::Timestamp;
  # use laravel_calendar::{Event, Repeat};
  use laravel::time::tz::TimeZone;

  let bins = Event::create("Bins out")
      .starts_at(date(2027, 3, 4))
      .all_day_in(TimeZone::get("America/New_York")?)
      .repeat(Repeat::weekly());

  let now: Timestamp = "2027-03-11T12:00:00Z".parse()?;
  assert_eq!(bins.next_after(now), Some("2027-03-18T04:00:00Z".parse()?));   // Thursday 00:00 EDT
  # Ok::<(), Box<dyn std::error::Error>>(())
  ```

  The zone is only for `next_after` and `occurrences_after`: a calendar file and a link have no
  zone for a day, and a timed event's start has its own.

## Add-to-calendar links

```rust
# use laravel::time::Timestamp;
# let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
# let event = laravel_calendar::Event::create("Launch").starts_at(starts);
let links = event.links();

links.google()?;     // Google Calendar's new-event page, with the time zone and repeats
links.outlook()?;    // Outlook.com
links.office365()?;  // Microsoft 365 (Outlook for work and school)
links.yahoo()?;      // Yahoo Calendar
links.ics()?;        // the event as an .ics file in a data: URL
# Ok::<(), Box<dyn std::error::Error>>(())
```

The formats are spatie/calendar-links'. Links leave out the organizer and the attendees, as pages
and emails that carry them can be read by others. Only `ics()` has the whole of a repeating event:
Outlook and Yahoo add its first occurrence, and Google repeats it without the `.except(..)` days.
Gmail and Outlook drop `data:` links from email, so email an invite instead of `ics()`.

## Email an invite

```rust,no_run
# use laravel_calendar::{Event, Invite};
use laravel::mail;

# async fn example(event: Event) -> laravel::Result<()> {
mail::queue(Invite::request(&event).await?).await?;   // the invite, then each update
mail::queue(Invite::cancel(&event).await?).await?;    // the cancellation
# Ok(()) }
```

- An `Invite` is a mailable that goes to the event's **attendees**, so it needs no `mail::to`. Its
  recipients are only ever the attendees your code gave the event.
- It carries `invite.ics` as `text/calendar; charset=utf-8; method=REQUEST` (or `CANCEL`), which
  is what makes Gmail, Outlook and Apple Mail show it as an invite.
- **Updates**: send `Invite::request` again after changing the event. Its `SEQUENCE` is kept in the
  database per uid: the same event again gets the same number, a changed one the next number, and
  servers sending at once never give two changes one number. A cancellation is always newer.
- The organizer is the event's, or else your `MAIL_FROM_ADDRESS`; answers go to it.
- The subject is `Invitation: Launch @ Fri Dec 11, 2026 15:00 (UTC)` (`Updated invitation: ..`,
  `Cancelled: ..`), or `.subject(..)`. The body is the view `calendar::invite` on the framework's
  mail layout: copy it to `resources/views/vendor/calendar/invite.html` to change it.
- To put the invite in an email of your own, such as the one with the tickets, attach it:
  `message.attach(invite.attachment())`.
- To look at one without a mail provider (the log mailer shows only the text), `invite.ics()` is
  its calendar and `mail::render(invite)?.to_mime().await?` the whole email.

## Serve a feed

```rust,no_run
use laravel::prelude::*;
use laravel_calendar::{Calendar, CalendarRoutes, Event, FeedUrl};
# use laravel::time::Timestamp;
# #[laravel::model::model] pub struct Booking { pub id: i64, pub title: String, pub starts_at: Timestamp, pub updated_at: Timestamp }

pub async fn team() -> laravel::Result<Calendar> {
    let bookings = Booking::query().get().await?;
    Ok(Calendar::create("Team").events(bookings.iter().map(|booking| {
        Event::create(&booking.title)
            .uid_for(booking)
            .starts_at(booking.starts_at)
            .updated_at(booking.updated_at)
    })))
}

pub fn routes(route: &mut Router) {
    route.calendar("/calendars/team.ics", team);
}

# fn link() -> laravel::Result<()> {
let url = FeedUrl::new(route!(team)?);   // url.webcal() for Apple and Outlook, url.https() for Google
# Ok(()) }
```

The feed is read from the database on every request. `route.calendar` answers `text/calendar`
with an ETag, and `304 Not Modified` to a calendar app that already has the same contents: the
same data always gives the same file, as each event's `DTSTAMP` is its `updated_at` (or its start).
It starts no session and sets no cookie, in `src/routes/web.rs` too, as calendar apps send none
back. `Calendar::create("Team").refresh_interval(1.hour())` asks subscribers to look every hour
(`REFRESH-INTERVAL`, `X-PUBLISHED-TTL`).

A feed shows its events as you build them, attendees and organizer included, which a private
feed may want and a public one mustn't: leave `.attendee(..)` out of a public feed's events.

## Give each user a private feed

```rust,no_run
use laravel::model::model;
use laravel_calendar::{Calendar, CalendarFeed, CalendarServiceProvider};

#[model]
pub struct User {
    pub id: i64,
    pub name: String,
}

impl CalendarFeed for User {
    async fn calendar_feed(&self) -> laravel::Result<Calendar> {
        // This user's bookings, read on every request...
        Ok(Calendar::create(format!("{}'s bookings", self.name)))
    }
}

# fn register(providers: &mut laravel::foundation::Providers) {
providers.add(CalendarServiceProvider::new().feed::<User>());
# }
# async fn example(user: User) -> laravel::Result<()> {
let url = user.calendar_feed_url().await?;   // https://acme.test/calendar/feeds/feed.ics?token=..&signature=..
user.revoke_calendar_feed().await?;          // that link stops working; the next one is new
# Ok(()) }
```

- The link is signed with `APP_KEY` and holds a random 40-character token, the same each time
  until it's revoked. A changed link is a 403, a revoked one a 404.
- The token is stored as its SHA-256, which a request is looked up by, and encrypted with
  `APP_KEY` so the user's page can show the link again: the database alone gives neither.
- The token rides in the query string, which Laravel Rust leaves out of its logs and traces. A
  proxy's access log (nginx, a load balancer) still records whole URLs, as it does for any secret
  calendar address, so keep those logs as private as the feeds.
- Rotating `APP_KEY` keeps the links working while the old key is in `APP_PREVIOUS_KEYS`, as
  Laravel rotates keys. Calendar apps never learn a new link, so keep it there for as long as
  subscriptions should work: without it the old links answer 403 for good, and
  `calendar_feed_url()` hands out a new one that each subscriber has to add again.
- Show both links: `url.webcal()` opens Apple Calendar's and Outlook's subscribe dialog, and
  `url.https()` goes in Google Calendar's "From URL".

## A feed per team or home in an organization

With the `organization` feature, a private feed's link keeps the
[laravel-organization](https://github.com/riseno/laravel-organization) organization it was made
in, and its feed is read inside that organization, under its guard and row-level security.

```toml
laravel-calendar = { version = "0.4", features = ["organization"] }
laravel-organization = "0.6"
```

```rust,no_run
# #[cfg(feature = "organization")]
# mod example {
use laravel::model::model;
use laravel_calendar::{Calendar, CalendarFeed, CalendarServiceProvider};
use laravel_organization::belongs_to_organization;

#[belongs_to_organization]
#[model]
pub struct Household {
    pub id: i64,
    pub organization_id: i64,
    pub name: String,
}

impl CalendarFeed for Household {
    async fn calendar_feed(&self) -> laravel::Result<Calendar> {
        // Inside the household's organization: read its rows with ::scoped(), as in a request...
        Ok(Calendar::create(&self.name))
    }
}

# fn register(providers: &mut laravel::foundation::Providers) {
providers.add(CalendarServiceProvider::new().scoped_feed::<Household>());
# }
// In a request behind IdentifyOrganization, or inside organization.execute(..)
# async fn example(household: Household) -> laravel::Result<()> {
let url = household.calendar_feed_url().await?;
household.revoke_calendar_feed().await?;   // a reset: the old link answers 404
# Ok(()) }
# }
```

- `scoped_feed::<M>()` is for a model scoped to an organization (`#[belongs_to_organization]`):
  the feed reads the row with `M::scoped()` inside the link's organization, so another
  organization's row is a 404 on every database, and a link made outside any organization is
  laravel-organization's `NoCurrentOrganization`. A project's model (`#[belongs_to_project]`)
  isn't supported: the link keeps the organization, not the project.
- `feed::<M>()` stays for a model that isn't scoped, such as your `User`: a link made inside an
  organization has its feed read inside it, and the user has a link for each organization. It
  works until it's revoked, so revoke it when they leave, in a `MemberRemoved` listener:
  `event.organization.execute(|| user.revoke_calendar_feed())`.
- The route finds the token outside any organization (`calendar_feed_tokens` isn't scoped, and
  it's on the central database), then reads the organization again on every request, as
  `InOrganization` does for a job: a trashed or deleted organization's feeds answer 404, and a
  suspended one's 403 until it's unsuspended. A purge deletes its links.
- Row-level security needs nothing more: the row and your `calendar_feed` run in `execute`'s
  transaction, with the organization set.

## Read the answers

When someone clicks Yes, No or Maybe, their calendar emails a `METHOD:REPLY` to the organizer.
With [laravel-mailbox](https://github.com/riseno/laravel-mailbox) on the organizer's address:

```rust,no_run
# mod laravel_mailbox {
#     pub struct Address { pub name: Option<String>, pub email: String }
#     pub struct Attachment { pub name: Option<String>, pub content_type: String, pub content: Vec<u8> }
#     pub struct InboundEmail { pub from: Option<Address>, pub attachments: Vec<Attachment> }
# }
use laravel_calendar::{Reply, Rsvp};

async fn rsvp(email: laravel_mailbox::InboundEmail) -> laravel::Result<()> {
    let calendars = email.attachments.iter().filter(|attachment| {
        attachment.content_type.starts_with("text/calendar") || attachment.content_type.starts_with("application/ics")
    });
    for attachment in calendars {
        let Ok(reply) = Reply::parse(&String::from_utf8_lossy(&attachment.content)) else { continue };
        let sender = email.from.as_ref().map(|from| from.email.to_ascii_lowercase());
        if sender.as_deref() != Some(reply.attendee.as_str()) {
            continue; // anyone can send an email: only take an answer from the attendee themselves
        }
        // Find reply.uid's event and its attendee reply.attendee in your tables, and save
        // reply.rsvp (Rsvp::Accepted, Declined or Tentative), a model column of its own...
    }
    Ok(())
}
```

A reply never adds anyone: match it to an attendee you already have. A `From` header can be
forged too, so only trust it as far as your mail provider checked it (SPF, DKIM, DMARC).

## Read an invite

To make an event of yours from an invite someone emailed, such as one from Google Calendar,
Outlook or Apple Calendar, read its times and repeat back:

```rust
use laravel_calendar::{Event, parse};

let ics = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nPRODID:Microsoft Exchange Server 2010\r\nBEGIN:VEVENT\r\n\
    SUMMARY;LANGUAGE=en-GB:PTA meeting\r\nDTSTART;TZID=GMT Standard Time:20270112T190000\r\n\
    DTEND;TZID=GMT Standard Time:20270112T203000\r\n\
    RRULE:FREQ=WEEKLY;UNTIL=20270323T190000Z;INTERVAL=2;BYDAY=TU;WKST=SU\r\n\
    EXDATE;TZID=GMT Standard Time:20270209T190000\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

let calendar = parse(ics)?;
let invite = calendar.events()[0];
let mut event = Event::create(invite.get("SUMMARY").unwrap_or_default())
    .starts_at(invite.starts_at()?)   // 19:00 in Europe/London
    .ends_at(invite.ends_at()?);
if let Some(repeat) = invite.repeat()? {
    event = event.repeat(repeat);    // every other Tuesday until March 23
}
for day in invite.except()? {
    event = event.except(day);
}
event.validate()?;
# Ok::<(), laravel_calendar::Error>(())
```

- **Times**: `Z` is a `Timestamp`, a `TZID` a time in its zone, and `VALUE=DATE` a day. Outlook's
  Windows zone names (`GMT Standard Time`, or Exchange 2010's `(UTC-05:00) Eastern Time (US &
  Canada)`) are read as the IANA zones CLDR maps them to. `ends_at()` is `DTEND`, or the start plus
  `DURATION`; for an all-day event it's the last day, as `.ends_at(..)` takes it.
- **Repeats**: `repeat()` is the `Repeat` that writes the same `RRULE`. A rule a `Repeat` can't
  hold, such as every hour, `BYHOUR`, or `BYSETPOS` over several days, is `Error::Unsupported`
  (422) rather than a repeat that is wider or narrower than the invite's. Outlook's `WKST=SU` is
  fine, unless it changes which weeks a repeat every few weeks falls in.
- A time without a zone (floating) or in a zone that is neither IANA's nor Windows' (`Customized
  Time Zone`) is `Error::Unsupported` too. `RDATE` isn't read, and an invite's change to one
  occurrence is another `VEVENT` in `events()`, with a `RECURRENCE-ID`.

## Tickets from laravel-ticketing

With the `ticketing` feature, each holder gets one calendar entry per event: its description lists
their tickets and seats, so four tickets are one entry, a refund of one updates it, and the refund
of the last one cancels it.

```rust,no_run
# #[cfg(feature = "ticketing")]
# mod example {
use laravel_calendar::{Calendar, CalendarFeed, CalendarServiceProvider, ticketing};
# use laravel::mail::Message;
# #[laravel::model::model] pub struct User { pub id: i64, pub email: String }
# impl laravel_ticketing::HasTickets for User {}

// The buyer's private feed: their upcoming events, with your own if you like
impl CalendarFeed for User {
    async fn calendar_feed(&self) -> laravel::Result<Calendar> {
        Ok(Calendar::create("My tickets").events(ticketing::upcoming(self).await?))
    }
}

# async fn example(providers: &mut laravel::foundation::Providers, user: User, concert: laravel_ticketing::Event, mut message: Message) -> laravel::Result<()> {
providers.add(CalendarServiceProvider::new().feed::<User>().ticketing::<User>());

let event = ticketing::event(&concert).await?;           // for a public "what's on" calendar
let entry = ticketing::tickets(&user, &concert).await?;  // "2 tickets:\nReserved: Stalls, row A, seat 12 (ticket 7)\n.."

// The email with the tickets carries the invite
if let Some(invite) = ticketing::invite(&user, &concert).await? {
    message = message.attach(invite.attachment());
}

// After changing an event's time, name or venue
ticketing::send_updates::<User>(&concert).await?;
# Ok(()) }
# }
```

`.ticketing::<User>()` listens for `TicketTransferred`, `RefundIssued`, `OrderRefunded` and
`OrderCancelled`, once each (laravel-ticketing's inbox), and sends the holders their updated entry
or its cancellation. Only entries that were invited get one: an application that never sent an
invite never sends a cancellation. A ticket's new holder gets an invite when the old holder had
one. Entries' uids end in your uid domain, as `uid_for`'s do.

## Test your app

```rust,no_run
# use laravel_calendar::Invite;
use laravel::mail;
use laravel_calendar::InviteAssertions;

# async fn example() {
let mail = mail::fake();
// Book the launch...
mail.assert_invited("ann@example.com", |invite| {
    invite.summary() == "Launch" && invite.calendar().events()[0].get("LOCATION") == Some("Main hall")
});
mail.assert_not_cancelled("ann@example.com");
# }
```

`assert_invited`, `assert_cancelled`, `assert_not_invited` and `assert_not_cancelled` look at the
invites sent and queued, those attached to a `Message` of yours included, and say what there was
when they fail, at the line of your test. `invite.calendar()` reads its `.ics` back;
`laravel_calendar::parse(&response.text())` reads a feed's.

## How calendars show it

From each client's documented behavior; [check by hand](docs/api.md#checking-real-clients) before
you rely on one.

| | Invites | Feeds |
| --- | --- | --- |
| Gmail / Google Calendar | Reads the `text/calendar; method=REQUEST` part and shows the invite with Yes, Maybe and No to an address among the attendees; answers go to the organizer. Updates match by uid, a higher `SEQUENCE` wins. | "From URL" takes the `https://` link. Refreshes on Google's own schedule, which can take hours, and ignores `REFRESH-INTERVAL`. Shows `X-WR-CALNAME`. Reads the IANA zone in `TZID`. |
| Outlook (Outlook.com, Microsoft 365, desktop) | Matches by uid and `SEQUENCE`; a CANCEL removes the meeting. Builds its time zone from `VTIMEZONE`, so each zone gets one, with yearly rules. Laravel Rust 0.3 sends the invite as an attachment rather than next to the HTML, which some Outlook versions show as an `.ics` file to open instead of with buttons: check yours. | "Subscribe from web" takes either link; `webcal://` opens the desktop app. Refreshes every few hours, the desktop app as `X-PUBLISHED-TTL` asks. |
| Apple Mail / Calendar | Shows the attached invite with Accept, Maybe and Decline. | `webcal://` opens the subscribe dialog; the refresh is the subscriber's own setting, `REFRESH-INTERVAL` its default. |

## Not supported yet

- A `text/calendar` part next to the HTML (`multipart/alternative`), which Laravel Rust 0.3's mail
  can't add: the invite is an attachment.
- Changing or cancelling one occurrence of a repeating event (`RECURRENCE-ID`), `RDATE`, floating
  times, and to-dos, journals and free/busy.
- Repeats more often than daily, or by week number, day of the year, hour or position
  (`BYSETPOS`, except on one weekday), and more than one month or day of the month.
- Guests of laravel-ticketing (orders without a user) get no calendar entries.

## Testing the crate

`cargo test --all-features` runs everything on SQLite. [docs/api.md](docs/api.md#testing-the-crate)
says how to run it on PostgreSQL and MySQL, as CI does.

## License

MIT
