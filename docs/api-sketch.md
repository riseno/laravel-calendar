# laravel-calendar: API sketch

Written before the code, to settle names and shapes, and kept as the design the crate grew from.
The README and `docs/api.md` show the shipped API; where they differ from this file, they are
right. What the security review and the dogfood test changed is listed at the end, and the
examples below read as they did then; the ones that moved:

- A private feed's link is `/calendar/feeds/feed.ics?token=..&signature=..`, not
  `/calendar/feeds/{token}.ics?signature=..`.
- `ticketing::upcoming(&user)` returns the entries (`Vec<Event>`), not a `Calendar`; wrap them
  in `Calendar::create(..)` in `calendar_feed`.
- An invite needs a uid; `Event::uid_for(&model)` makes one.

## What people do with it, in order of how often

1. Put an event on a page: "Add to Google Calendar", "Outlook", "Apple (.ics)".
2. Email an invite that Gmail and Outlook show with Yes / No / Maybe, then an update, then maybe a
   cancellation.
3. Give each user a private calendar link they subscribe to once, which shows their bookings or
   tickets as they change.
4. Serve a public calendar (a team's, a venue's) at a fixed URL.

## Building calendars

Fluent builders, as spatie/icalendar-generator's: a `Calendar` holds `Event`s, each built from
its title.

```rust
use laravel_calendar::{Calendar, Event, Repeat};
use laravel::time::ToSpan;

let calendar = Calendar::create("Team")
    .refresh_interval(1.hour())
    .event(
        Event::create("Launch")
            .uid("launch-2026@acme.test")
            .starts_at(starts)              // a Timestamp (UTC) or a ZonedDateTime (its zone)
            .ends_at(starts.plus(1.hour()))
            .location("Main hall")
            .description("Cake at four.")
            .organizer(("events@acme.test", "Acme Events"))
            .attendee("ann@example.com")
            .alarm_before(15.minutes()),
    )
    .event(Event::create("Holiday").starts_at(date(2026, 12, 24)).ends_at(date(2026, 12, 26)))
    .event(
        Event::create("Standup")
            .starts_at(ten_am_in_london)
            .repeat(Repeat::weekly().on([Monday, Wednesday]).until(date(2027, 3, 31)))
            .except(date(2026, 12, 23)),
    );

let ics: String = calendar.to_ics()?;
```

- `starts_at` / `ends_at` take a `Timestamp` (written in UTC), a `ZonedDateTime` (written with
  its `TZID`, and the calendar gets a `VTIMEZONE` for it) or a `civil::Date` (all day). With dates,
  `ends_at` is the **last day**, inclusive, as people say it ("24 to 26 December"); the file says
  the day after, as iCalendar does.
- `uid` is the event's identity in everyone's calendar. Invites need one (updates find the event
  by it); feeds and links use a stable hash of the title and start when it's missing.
- One way to set each thing: no `set_*`, no `with_*`, no raw properties.
- `to_ics()` returns `Result`: an event without a start, ending before it starts, or mixing a date
  and a time is an error that says which event and what to change. Text is escaped and folded,
  never refused.
- Considered: wrapping the `icalendar` crate's writer. Rejected after probing 0.17.17: it has no
  VTIMEZONE, and CR/LF or quotes in NAME, URL, SUMMARY or a parameter value come out raw, which
  lets a title add properties. The writer is ~200 lines of our own; `icalendar`'s parser checks it
  in the tests.

## Add-to-calendar links

```rust
let links = event.links();
links.google();     // https://calendar.google.com/calendar/render?action=TEMPLATE&...
links.outlook();    // Outlook.com
links.office365();  // Microsoft 365
links.yahoo();
links.ics();        // data:text/calendar;charset=utf-8;base64,...
```

The same `Event` as feeds and invites, so a page, an email and a feed agree. Formats follow
spatie/calendar-links (current master).

## Feeds

A route helper, as spatie/laravel-feed's `Route::feeds()`:

```rust
use laravel_calendar::CalendarRoutes;

route.calendar("/calendars/team.ics", calendars::team);   // GET, text/calendar, ETag, 304

pub async fn team() -> laravel::Result<Calendar> { /* from the database, each request */ }
```

A handler returning a `Calendar` answers `text/calendar; charset=utf-8`. The helper adds
`CacheHeaders::new().no_cache().etag()`, so a client that sends the ETag back gets a 304. The body
is the same for the same data (`DTSTAMP` is the event's `updated_at`, else its start, as
spatie/calendar-links does), which is what makes the ETag work.

Private feeds come from a model:

```rust
impl CalendarFeed for User {
    async fn calendar_feed(&self) -> laravel::Result<Calendar> {
        let bookings = Booking::query().filter(Booking::user_id.eq(self.id)).get().await?;
        Ok(Calendar::create("My bookings").events(bookings.iter().map(Booking::to_event)))
    }
}

providers.add(CalendarServiceProvider::new().feed::<User>());

let url = user.calendar_feed_url().await?;   // FeedUrl
url.https();    // https://acme.test/calendar/feeds/{token}.ics?signature=...
url.webcal();   // webcal://acme.test/calendar/feeds/{token}.ics?signature=...
user.revoke_calendar_feed().await?;          // the old links stop working
```

- The token is `str::random(40)`, stored as its SHA-256 (the lookup) and encrypted with the app
  key (so the page can show the link again). A leaked database gives neither.
- The URL is signed (`url::signed_route`), so a request with a changed URL is a 403 before any
  lookup; the token makes it revocable. Rotating `APP_KEY` with `APP_PREVIOUS_KEYS` keeps links.
- One route for every model type: the token's row names the owner by morph name and key.

## Invites

```rust
let invite = Invite::request(&event).await?;   // METHOD:REQUEST, SEQUENCE from the database
mail::queue(invite).await?;                    // to the event's attendees

mail::queue(Invite::cancel(&event).await?).await?;   // METHOD:CANCEL, STATUS:CANCELLED
```

- An `Invite` is a mailable whose recipients are the event's attendees, as a `#[mail(to)]` field
  is, so `mail::queue(invite)` needs no `to`. Attendees come from the app's code only.
- SEQUENCE: table `calendar_sequences` (uid, sequence, fingerprint). Each invite hashes the event
  without DTSTAMP, SEQUENCE and attendees; a new hash adds one, in a transaction that locks the
  row, so two servers sending the same change send the same number, and different changes get
  different numbers. A cancel changes STATUS, so it is always newer.
- The `.ics` goes as an attachment `invite.ics`, `text/calendar; charset=utf-8; method=REQUEST`:
  Laravel Rust 0.3's `Message` can't add a `text/calendar` alternative next to the HTML (an
  upstream hook). Gmail and Apple Mail read attached invites; Outlook is to check by hand.
- `invite.attachment()` puts the same invite in any other email (a ticket email).
- Subject "Invitation: Launch @ Thu Dec 11, 2026 15:00 (UTC)", "Updated invitation: ...",
  "Cancelled: ...", or `.subject(..)`. The body is the package view `calendar::invite` on the
  framework's mail layout; copy it to `resources/views/vendor/calendar/invite.html` to change it.

RSVPs: `Reply::parse(ics)` reads a METHOD:REPLY (uid, attendee, `Rsvp`, sequence). With
laravel-mailbox, find the `text/calendar` attachment and match the attendee against your own list
for that uid, and the sender: the reply never adds anyone.

## Testing

```rust
let mail = mail::fake();
// ...
mail.assert_invited("ann@example.com", |invite| invite.summary() == "Launch");
mail.assert_cancelled("ann@example.com", |invite| invite.uid() == "launch-2026@acme.test");

let calendar = laravel_calendar::parse(&response.text())?;   // feeds
calendar.events()[0].get("SUMMARY");
invite.calendar().events()[0].get("LOCATION");               // an invite's .ics
```

`InviteAssertions` extends `MailFake` and looks at sent and queued invites. `parse` reads any
iCalendar text into components and properties, which `Reply` uses too.

## laravel-ticketing (feature `ticketing`)

```rust
let event = laravel_calendar::ticketing::event(&concert).await?;        // a ticketing Event
let entry = laravel_calendar::ticketing::tickets(&user, &concert).await?; // their seats
// the ticket email carries the invite:
if let Some(invite) = laravel_calendar::ticketing::invite(&user, &concert).await? {
    message = message.attach(invite.attachment());
}
// the buyer's feed:
impl CalendarFeed for User {
    async fn calendar_feed(&self) -> laravel::Result<Calendar> {
        laravel_calendar::ticketing::upcoming(self).await
    }
}
// updates and cancellations on TicketTransferred, RefundIssued, OrderRefunded, OrderCancelled:
CalendarServiceProvider::new().feed::<User>().ticketing::<User>()
```

One entry per holder per event (UID `ticketing-event-{event}-user-{user}@{APP_URL host}`), listing their valid
tickets and seats, so four tickets are one calendar entry, a refund of one is an update, and the
last refund is a cancellation. The listeners only update holders whose entry was invited before
(the sequence table knows), so an app that never sent invites never sends a cancellation.

## Errors

One `thiserror` + `Status` enum, `#[non_exhaustive]`; each message names the event and the next
step ("The event `Launch` has no start: call .starts_at(..)").

## What changed while building it

- The private feed handler is internal: `calendar_feed_url()` is the one way to link to it, so it
  isn't exported.
- `ticketing::send_updates::<User>(&show)` was added for event changes, which laravel-ticketing 0.1
  publishes no domain event for; it takes the user model, which loads the holders' emails.
- Seat lines read `Reserved: Stalls, row A, seat 12 (ticket 7)`, as laravel-ticketing's seat
  labels already say "Stalls, row A, seat 12".
- The RRULE parts are written in RFC 5545's examples' order (`BYMONTH`, `BYDAY`, `BYMONTHDAY`).
- After the security review, the private feed's token moved from the path to the query string
  (`/calendar/feeds/feed.ics?token=..&signature=..`), since Laravel Rust logs and traces paths.
- After the dogfood test: `ticketing::upcoming` returns the entries, so a buyer's feed can be
  named and hold the app's own events; `Event::uid_for(&model)` and `CALENDAR_UID_DOMAIN` give
  uids at the app's own domain (ticketing's too); a URL that isn't a web page is `Error::BadUrl`,
  not dropped; `event.validate()`; `Rsvp` is a `laravel::Enum` column; links leave out the
  organizer as well; `route.calendar` keeps no session; the assertions read invites attached to a
  `Message`; and the `ticketing` feature is on laravel-ticketing 0.2.
