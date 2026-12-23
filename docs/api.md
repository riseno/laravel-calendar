# laravel-calendar reference

The [README](../README.md) shows each task; this is every public item, what the package stores and
sends, and how to check it in real calendar apps.

- [Calendar](#calendar)
- [Event](#event)
- [Times, repeats, attendees](#times-repeats-attendees)
- [Links](#links)
- [Feeds](#feeds)
- [Invites](#invites)
- [Replies](#replies)
- [Reading iCalendar](#reading-icalendar)
- [Testing your app](#testing-your-app)
- [laravel-ticketing](#laravel-ticketing)
- [Errors](#errors)
- [Tables, routes and settings](#tables-routes-and-settings)
- [What the files say](#what-the-files-say)
- [Checking real clients](#checking-real-clients)
- [Testing the crate](#testing-the-crate)

## Calendar

| Item | Does |
| --- | --- |
| `Calendar::create(name)` | A calendar named `name` (`NAME`, `X-WR-CALNAME`) |
| `Calendar::default()` | A calendar without a name |
| `.description(text)` | `DESCRIPTION`, `X-WR-CALDESC` |
| `.refresh_interval(span)` | `REFRESH-INTERVAL;VALUE=DURATION` and `X-PUBLISHED-TTL`, such as `1.hour()` |
| `.event(event)`, `.events(iter)` | Adds events |
| `.to_ics() -> Result<String, Error>` | The text: CRLF, folded at 75 octets, a `VTIMEZONE` per zone used |
| `impl IntoResponse` | `text/calendar; charset=utf-8`; an event that can't be written is left out, and a URL that isn't a web page, with a warning in the log that names the event |

## Event

| Item | Writes |
| --- | --- |
| `Event::create(title)` | `SUMMARY` |
| `.uid(uid)` | `UID`; without it, `{hash of title and start}@{domain}` (invites need one) |
| `.uid_for(&model)` | `UID:{morph name}-{key}@{domain}`, such as `booking-42@acme.test` |
| `.starts_at(at)`, `.ends_at(at)` | `DTSTART`, `DTEND`; see [times](#times-repeats-attendees) |
| `.all_day_in(zone)` | Nothing in the file: the `TimeZone` an all-day event's days are in, for `next_after` and `occurrences_after` (midnight there, not UTC); a timed start keeps its own |
| `.location(text)` | `LOCATION` |
| `.description(text)` | `DESCRIPTION` |
| `.url(url)` | `URL`: an `http://` or `https://` link, else `Error::BadUrl` |
| `.organizer(address)` | `ORGANIZER;CN=..:mailto:..`; invites default to `MAIL_FROM_ADDRESS`/`MAIL_FROM_NAME` |
| `.attendee(attendee)` | `ATTENDEE;CUTYPE=INDIVIDUAL;ROLE=..;PARTSTAT=..[;RSVP=TRUE][;CN=..]:mailto:..` |
| `.alarm_before(span)` | `VALARM` with `ACTION:DISPLAY`, `TRIGGER:-PT15M` |
| `.status(EventStatus)` | `STATUS`: `Confirmed`, `Tentative`, `Cancelled` |
| `.category(name)` | `CATEGORIES`, comma-separated |
| `.repeat(Repeat)` | `RRULE` |
| `.except(at)` | `EXDATE`, in the start's form |
| `.updated_at(timestamp)` | `LAST-MODIFIED`, and `DTSTAMP` outside invites |
| `.links() -> Links` | [Add-to-calendar links](#links) |
| `.validate() -> Result<(), Error>` | The checks `to_ics` makes, to refuse a form's event before saving it |
| `.next_after(timestamp) -> Option<Timestamp>` | When it next starts, strictly after `timestamp`: see [when it starts](#when-it-starts) |
| `.occurrences_after(timestamp) -> impl Iterator<Item = Timestamp>` | Every start after `timestamp`, in order; endless without `times` or `until` |

`{domain}` is `CALENDAR_UID_DOMAIN`, or else `APP_URL`'s host (`localhost` outside an
application). Set it once: a calendar keeps an event whose uid changed as a copy that no update
or cancellation reaches.

Addresses are anything that becomes a `laravel::mail::Address`: `"ann@example.com"`,
`("ann@example.com", "Ann Lee")`, an `Address`, or your `User` once it implements
`From<&User> for Address`.

## Times, repeats, attendees

`EventTime` is what `starts_at`, `ends_at`, `except` and `Repeat::until` take:

| From | Is written as |
| --- | --- |
| `Timestamp` | `20261211T150000Z` |
| `ZonedDateTime` with an IANA zone | `DTSTART;TZID=Europe/London:20261207T100000`, with a `VTIMEZONE` |
| `ZonedDateTime` in UTC, or with a fixed offset | UTC, as a `Timestamp` |
| `civil::Date` | `DTSTART;VALUE=DATE:20261224`; `ends_at` is the last day, `DTEND` the day after |

`Repeat`: `daily()`, `weekly()`, `monthly()`, `yearly()`, then `.every(n)` (`INTERVAL`),
`.times(n)` (`COUNT`) or `.until(at)` (`UNTIL`; the last call wins), `.on([Weekday..])`,
`.on_the(nth, Weekday)` (`BYDAY=-1FR`), `.on_day(n)` (`BYMONTHDAY`), `.in_month(n)` (`BYMONTH`).
`UNTIL` is a date for an all-day event and a UTC time otherwise; a date given to a timed event
means the end of that day in the start's zone, so that day's occurrence is kept.

A `Repeat` reads back, as built or as `Component::repeat()` parsed it (`Repeat` is `PartialEq`):

| `repeat.` | Returns |
| --- | --- |
| `frequency()` | `Frequency`: `Daily`, `Weekly`, `Monthly`, `Yearly` |
| `interval()` | `u32`, 1 unless `every(n)` |
| `count()` | `Option<u32>`, the `times(n)` |
| `until_at()` | `Option<EventTime>`, the `until(at)` |
| `days()` | `&[(i8, Weekday)]`, `on` as `(0, day)` and `on_the(nth, day)` as `(nth, day)` |
| `month_day()` | `Option<i8>`, the `on_day(n)` |
| `month()` | `Option<i8>`, the `in_month(n)` |

`Attendee::new(address)`, `.optional()` (`ROLE=OPT-PARTICIPANT`), `.answered(Rsvp)` (`PARTSTAT`;
`RSVP=TRUE` only while it's `NeedsAction`). `Rsvp`: `NeedsAction`, `Accepted`, `Declined`,
`Tentative`, a `laravel::Enum`: a model column, a form field and JSON hold `needs_action` (the default),
`accepted`, `declined` or `tentative`.

### When it starts

`next_after` and `occurrences_after` follow RFC 5545 §3.3.10 on the wall clock the event is
written in: its IANA zone, or UTC for a `Timestamp`, a fixed offset or a day.

- The start is the first occurrence, even when the rule wouldn't pick it (§3.8.5.3). `times`
  counts the `except` days too; `until` is the end of the series as `UNTIL` writes it.
- Parts the rule leaves out come from the start, as in dateutil: a weekly repeat is on the
  start's weekday, a monthly one on its day of the month, a yearly one on its date. Days that
  don't exist are skipped, so monthly from the 31st skips shorter months and yearly from
  February 29 waits for a leap year. Weeks start on Monday (`WKST=MO`, the default).
- `on_the(nth, day)` counts within the month for monthly repeats and yearly ones with
  `in_month`, and within the year for other yearly ones; daily and weekly repeats, which RFC 5545
  gives no numbers, ignore `nth`, as dateutil does.
- Daylight saving: the time on the clock stays. A time the clocks skip takes the offset from
  before the change (§3.3.5; Jiff's `Compatible`, which the `rrule` crate agrees with), so 02:30
  on the morning New York springs forward is 03:30 EDT and the day keeps its occurrence, where
  §3.3.10 would drop it. A time that happens twice is the first.
- An all-day event's days start at midnight UTC, or at midnight in the zone `.all_day_in(zone)`
  gives them, as its clocks go: midnight GMT then BST in London, EST then EDT in New York. On a
  day whose midnight the clocks skip (Santiago on 2027-09-05) it starts at 01:00, by the same
  rule as any time in a gap, and on one where midnight happens twice (Havana on 2027-11-07) at the
  first. Its `except` days and an `until` date are days in that zone too.
- `None` (an empty iterator) for an event `validate` refuses, and for a rule that picks no day in
  the 400 years after which the calendar repeats, such as `daily().in_month(2).on_day(30)`.
- A repeat with no `times` starts a period before the one `after` falls in, so a daily repeat
  from 1900 takes as long as one from last week. With `times`, it counts from the start.

## Links

| `event.links().` | Opens |
| --- | --- |
| `google()` | `https://calendar.google.com/calendar/render?action=TEMPLATE&dates=..&ctz=..&text=..&details=..&location=..&recur=RRULE:..` |
| `outlook()` | `https://outlook.live.com/calendar/action/compose?path=/calendar/action/compose&rru=addevent&startdt=..&enddt=..[&allday=true]&subject=..&body=..&location=..` |
| `office365()` | The same on `https://outlook.cloud.microsoft/calendar/deeplink/compose` |
| `yahoo()` | `https://calendar.yahoo.com/?v=60&ST=..&ET=..` (or `&DUR=allday`) `&TITLE=..&DESC=..&in_loc=..` |
| `ics()` | `data:text/calendar;charset=utf-8;base64,..` |

Each returns `Result<String, Error>`, failing as `to_ics` would. Values are percent-encoded
(RFC 3986 unreserved characters stay), zone names too. Google gets a zoned event's local times
with `ctz` (or `stz` and `etz`), Outlook UTC, Yahoo the event's wall time. The organizer and the
attendees are left out, of `ics()` too. A repeating event: Google gets its `RRULE` without its
`EXDATE`s, Outlook, Microsoft 365 and Yahoo its first occurrence, and `ics()` all of it.

## Feeds

| Item | Does |
| --- | --- |
| `route.calendar(uri, handler)` (`CalendarRoutes` on `Router`) | `GET`/`HEAD` with `CacheHeaders::new().no_cache().etag()`: an ETag of the body, `304` when it matches; without `StartSession` and `PreventRequestForgery`, so no session or cookie in the `web` group |
| `trait CalendarFeed: Model` | `async fn calendar_feed(&self) -> Result<Calendar>`, called on each request |
| `.calendar_feed_url() -> Result<FeedUrl>` | The row's signed link, made on first use, the same afterwards; a new one when `APP_KEY` and `APP_PREVIOUS_KEYS` no longer open the old (keep a rotated key in `APP_PREVIOUS_KEYS` while subscriptions should work) |
| `.revoke_calendar_feed()` | Deletes the row's token: its links answer 404 |
| `CalendarServiceProvider::new().feed::<M>()` | Serves `M`'s feeds; without it `calendar_feed_url` is `Error::FeedNotRegistered` |
| `.scoped_feed::<M>()` (feature `organization`, `M: BelongsToTenant`) | Serves the feeds of a model scoped to a laravel-organization organization: the row is read with `M::scoped()` inside the link's organization; a link made outside any is `laravel_organization::Error::NoCurrentOrganization` |
| `FeedUrl::new(url)`, `.https()`, `.webcal()`, `Display` | A feed's two links; serializes as `{"https", "webcal"}`; `Debug` leaves out the query |

The private route is `GET /calendar/feeds/feed.ics?token=..&signature=..`, outside the `web` group
(no session, no CSRF), with `ValidateSignature` (403) and
`CacheHeaders::new().private().no_cache().etag()`. The token is in the query string because Laravel
Rust logs and traces each request's path, and not its query.
A token that's unknown, revoked or whose owner is gone is a 404. Calendar apps don't add query
parameters, so the route ignores none; `APP_SIGNED_URL_IGNORE` still applies.

The signature covers the scheme and host. Serve the application over HTTPS and redirect `http://`
to it, keeping the query, as production sites do: some apps fetch a `webcal://` link over `http://`
first. Behind a load balancer, [trust it](https://github.com/laravel/rust-framework/blob/0.x/docs/middleware.md#trusting-proxies)
so requests show as `https`.

Rotating `APP_KEY` is Laravel's: put the old key in `APP_PREVIOUS_KEYS`, and the old links keep
their signature and their token's encrypted copy. Calendar apps never learn a new link, so keep
the old key there for as long as subscriptions should work. Once it's gone, the old links answer
403, and `calendar_feed_url()` makes a new token and link that each subscriber adds again.

With the `organization` feature, a link keeps the organization that was current when
`calendar_feed_url()` made it (`organization_id`, `0` outside one), and an owner has a link in
each organization; `revoke_calendar_feed()` revokes the current organization's. The route reads
the token on the central database (`laravel_organization::central`) outside any organization,
then the organization again, as `InOrganization` does for a job: trashed or deleted is a 404,
suspended is `laravel_organization::Error::Suspended` (403). It loads the owner and calls
`calendar_feed` inside `organization.execute(..)`, so the guard and row-level security apply to
both, and a scoped owner of another organization is a 404. An `OrganizationPurged` listener
deletes the organization's links. `calendar_feed_tokens` isn't a scoped table and needs no
policy: `require_row_level_security()` starts with it.

## Invites

| Item | Does |
| --- | --- |
| `Invite::request(&event).await?` | `METHOD:REQUEST`, `SEQUENCE` from `calendar_sequences`, `DTSTAMP` now |
| `Invite::cancel(&event).await?` | `METHOD:CANCEL` with `STATUS:CANCELLED` |
| `.subject(text)` | Replaces the subject |
| `.attachment() -> Attachment` | `invite.ics`, `text/calendar; charset=utf-8; method=REQUEST` (or `CANCEL`) |
| `impl Mailable` | To the attendees; subject; view `calendar::invite`; the attachment |
| `.method()`, `.uid()`, `.sequence()`, `.summary()`, `.attendees()`, `.ics()`, `.calendar()` | What it says, for tests |
| `Method` | `Request`, `Cancel`; `.as_str()` |

The sequence: each invite hashes the event's lines without `DTSTAMP` and the attendees. In one
transaction (retried on deadlocks), an upsert on `uid` locks the row, then the row's hash is
compared: the same hash keeps the number, another adds one. A first invite is 0. A cancellation
changes `STATUS`, so it's newer than the request before it, and a request after it newer again.

The invite's view gets `title`, `when` (`Friday, December 11, 2026 15:00 – 16:30 (UTC)`),
`location`, `description`, `url`, `organizer` (name or email), `cancelled` and `updated`. Copy
`resources/views/invite.html` to `resources/views/vendor/calendar/invite.html` to change it; it
needs the application's MiniJinja views, as other mail does.

The email, as SES and SMTP send it (`Email::to_mime`): `multipart/mixed` with the
`multipart/alternative` text and HTML, then the calendar part with
`Content-Type: text/calendar; charset=utf-8; method=REQUEST` and
`Content-Disposition: attachment; filename="invite.ics"`, in 7bit, or quoted-printable for text
outside ASCII. Resend builds its own MIME from the attachment's `content_type`.

To see an invite before a real mailer: the log mailer logs the text body and `attachments=1`, not
the calendar. `invite.method()`, `.uid()`, `.sequence()` and `.ics()` say what it carries, and
`String::from_utf8(mail::render(invite)?.to_mime().await?)` is the whole email as SMTP sends it.

## Replies

`Reply::parse(ics) -> Result<Reply, Error>`: `uid`, `attendee` (lowercase email), `rsvp`,
`sequence` (0 when missing). Fails with `Error::NotAReply` without `METHOD:REPLY`, an event, a UID,
a `mailto:` attendee or its `PARTSTAT`, and `Error::Parse` for text that isn't iCalendar.

## Reading iCalendar

`laravel_calendar::parse(text) -> Result<Component, Error>` unfolds (CRLF or LF, space or tab) and
reads the outermost component. `Component { name, properties, components }`: `.get(name)` (the
first value), `.all(name)`, `.events()` (every `VEVENT` inside). `Property { name, params, value }`:
`.param(name)`. Names are capitals; values have TEXT escapes undone; quoted parameter values lose
their quotes.

An event's times and repeat, in the terms an `Event` is built with:

| `component.` | Reads |
| --- | --- |
| `starts_at() -> Result<EventTime, Error>` | `DTSTART`: `Z` → `Utc`, `TZID` → `Zoned`, `VALUE=DATE` (or eight digits) → `Date` |
| `ends_at() -> Result<EventTime, Error>` | `DTEND`, else the start plus `DURATION` (days on the calendar, hours on the clock), else the start; for a day, the last day (the day before `DTEND`) |
| `repeat() -> Result<Option<Repeat>, Error>` | `RRULE`: `FREQ` (daily to yearly), `INTERVAL`, `COUNT`, `UNTIL`, `BYDAY`, one `BYMONTHDAY`, one `BYMONTH`, `BYSETPOS` on one weekday (as `on_the`), `WKST` |
| `except() -> Result<Vec<EventTime>, Error>` | Every `EXDATE` value |

A `TZID` is looked up as an IANA name (also at the end of a globally unique one, such as
`/mozilla.org/20050126_1/Europe/London`), then as a Windows name (`GMT Standard Time`), then as a
Windows display name after its offset (`(UTC+00:00) Dublin, Edinburgh, Lisbon, London`, as
Exchange 2010 writes it, with `UTC` or `GMT`). Windows names map to IANA's as CLDR's
`windowsZones.xml` says (territory `001`, in `src/calendar/windows_zones.rs`), under IANA's current
names (`Asia/Kolkata`, `Europe/Kyiv`). Jiff reads the server's time zone database, so an old IANA
name in a `TZID` (`Asia/Calcutta`) needs its legacy names, which Debian and Ubuntu put in the
`tzdata-legacy` package.

`Error::Parse` is a value that isn't a date, time, duration or rule. `Error::Unsupported` is one an
`Event` can't hold: a floating time, an unknown zone (`Customized Time Zone`), more than one
`RRULE`, a repeat more often than daily, `BYHOUR`, `BYMINUTE`, `BYSECOND`, `BYWEEKNO`,
`BYYEARDAY` or any other part, more than one `BYMONTH` or `BYMONTHDAY` value, `BYSETPOS` with
other than one weekday, and a `WKST` other than Monday on a repeat every few weeks whose days fall
on both sides of it (`WEEKLY;INTERVAL=2;BYDAY=MO,SU;WKST=SU`). Numbers out of range (`BYDAY=60FR`)
are left to `validate`, which refuses them as `BadRepeat`. `RDATE` isn't read.

## Testing your app

`InviteAssertions` for `laravel::mail::MailFake`, over the invites sent and queued to an address,
and the `text/calendar` attachments of `Message`s (`message.attach(invite.attachment())`):

| Method | Passes when |
| --- | --- |
| `assert_invited(email, predicate)` | A request or update to `email` matches |
| `assert_cancelled(email, predicate)` | A cancellation to `email` matches |
| `assert_not_invited(email)` | No request went to `email` |
| `assert_not_cancelled(email)` | No cancellation went to `email` |

A failure lists every invite there was (method, title, uid, sequence and recipients), and points
at the line of the test that asserted. An invite in a mailable type of your own isn't seen:
attach it to a `Message`, or assert on `mail.sent::<YourMail>()`.

## laravel-ticketing

Feature `ticketing`, on laravel-ticketing 0.2.

| Item | Does |
| --- | --- |
| `ticketing::event(&show)` | The event as `ticketing-event-{id}@{domain}`: name, times, venue. `None` without a start |
| `ticketing::tickets(&user, &show)` | The holder's entry, `ticketing-event-{id}-user-{user}@{domain}`: one line per valid ticket (`Reserved: Stalls, row A, seat 12 (ticket 7)`), the tickets' time slot when they share one, the holder as attendee |
| `ticketing::invite(&user, &show)` | `Invite::request` of that entry, `None` without a start or an email |
| `ticketing::upcoming(&user) -> Vec<Event>` | An entry per event not yet over, soonest first, for `Calendar::create(..).events(..)` |
| `ticketing::send_updates::<User>(&show)` | Sends each invited holder their entry again, after the event changed |
| `CalendarServiceProvider::new().ticketing::<User>()` | Listens for `TicketTransferred`, `RefundIssued`, `OrderRefunded`, `OrderCancelled` |

`{domain}` is [the uid domain](#event). Each listener runs once per event id (`Inbox::once`, consumers
`laravel-calendar:ticket-transferred`, `:refund-issued`, `:order-refunded`, `:order-cancelled`).
For each holder whose entry was invited before (it has a `calendar_sequences` row), it queues the
entry again: a request while they hold tickets, else a cancellation. A transfer's new holder is
invited when the old holder's entry was.

## Errors

`laravel_calendar::Error`, `#[non_exhaustive]`, `Status` 500 unless noted; async calls return it
inside `laravel::Error` (`error.downcast_ref::<Error>()`). The 422s are about an event's own data
or text from outside, so a handler that returns them with `?` refuses the request.

| Variant | Message |
| --- | --- |
| `NoStart { event }` | The event `Launch` has no start: give it one with .starts_at(..). |
| `EndsBeforeStart { event }` (422) | The event `Launch` ends before it starts: give .ends_at(..) a time after .starts_at(..). |
| `MixedTimes { event }` (422) | ..starts and ends with different kinds of time: give .starts_at(..) and .ends_at(..) two dates for an all-day event, or two times. |
| `BadRepeat { event, part, value, range }` (422) | ..repeats with .on_day(40), which no calendar can read: give it a day from 1 to 31, or -1 to -31 from the end. |
| `BadUrl { event, url }` (422) | ..has a URL that isn't a web page: give .url(..) an http:// or https:// link. |
| `NoUid { event }` | ..has no uid, which an invite needs so that its updates and cancellation find it: give it one that never changes, such as .uid("booking-42@acme.test"). |
| `NoAttendees { event }` | ..has no attendees, so its invite would go to nobody: add them with .attendee(..). |
| `FeedNotRegistered { model }` | `User` isn't a calendar feed of this application: register it with CalendarServiceProvider::new().feed::<User>(). |
| `Parse { reason }` (422) | That isn't iCalendar text: line 2 ("SUMMARY") isn't a property: it has no `:`. (The line's first 40 characters, control characters escaped.) |
| `Unsupported { reason }` (422) | That event can't be read: its RRULE has BYHOUR, which a Repeat can't hold. |
| `NotAReply { reason }` (422) | That calendar isn't a reply to an invite: its METHOD isn't REPLY. |

## Tables, routes and settings

| Table | Columns |
| --- | --- |
| `calendar_feed_tokens` | `id`, `owner_type` (the model's morph name), `owner_id` (its key), `organization_id` (the link's organization, `0` outside one and without the `organization` feature), `token_hash` (SHA-256 hex, unique), `token` (encrypted with `APP_KEY`), timestamps; unique (`owner_type`, `owner_id`, `organization_id`) |
| `calendar_sequences` | `id`, `uid` (unique), `sequence`, `fingerprint` (SHA-256 hex), timestamps |

| Setting | Does |
| --- | --- |
| `CALENDAR_UID_DOMAIN` | The domain of the uids the package makes (`uid_for`, the fallback, ticketing's); `APP_URL`'s host without it |

It also reads `APP_URL` (links outside a request, the uid domain), `APP_KEY` and
`APP_PREVIOUS_KEYS` (signatures, token encryption), `APP_SIGNED_URL_IGNORE`, and
`MAIL_FROM_ADDRESS`/`MAIL_FROM_NAME` (the default organizer). With `APP_ENV=production` and the
provider registered, the application doesn't start unless `APP_URL` is an `http://` or `https://`
URL with a host other than `localhost`: "`APP_URL` is `..`: set it to your application's public
https:// URL, which feed links, invites and calendar uids use."

## What the files say

```text
BEGIN:VCALENDAR
VERSION:2.0
PRODID:-//Laravel Rust//laravel-calendar//EN
CALSCALE:GREGORIAN
METHOD:REQUEST                                  (invites only)
NAME:Team / X-WR-CALNAME:Team                   (feeds with a name)
REFRESH-INTERVAL;VALUE=DURATION:PT1H / X-PUBLISHED-TTL:PT1H
BEGIN:VTIMEZONE ... END:VTIMEZONE               (one per IANA zone the events use)
BEGIN:VEVENT
UID, DTSTAMP, SEQUENCE (invites), DTSTART, DTEND, RRULE, EXDATE, SUMMARY, DESCRIPTION,
LOCATION, URL, ORGANIZER, ATTENDEE, STATUS, CATEGORIES, LAST-MODIFIED, VALARM
END:VEVENT
END:VCALENDAR
```

- **Escaping**: TEXT values escape `\`, `;`, `,` and line breaks (CRLF, LF and a lone CR all become
  `\n`), and drop other control characters. Parameter values drop control characters, turn `"`
  into `'` and are quoted when they hold `:`, `;` or `,`. URIs drop control characters and encode
  spaces. Nothing a user types can end a line or add a property or a parameter.
- **Folding**: at 75 octets, never inside a UTF-8 character, continuations starting with a space.
- **DTSTAMP**: in an invite, when it was made; in a feed or a file, the event's `updated_at`, or
  else its start, so the same data gives the same bytes (and ETag), as spatie/calendar-links does.
- **VTIMEZONE**: from Jiff's bundled IANA database: the observance in effect when the zone's first
  event starts and every change until its last ends (at least a year on), each `DTSTART` in the
  local time before the change; the last daylight and standard changes get a yearly `RRULE`
  (`BYMONTH`, `BYDAY=2SU` or `-1SU`) when the next year's change follows it, as Google exports.
  A zone that never changes gets one `STANDARD` from 1970. UTC gets none.

## Checking real clients

The tests check the files against RFC 5545 and two parsers; whether a client shows them as
intended needs real accounts. With `MAIL_MAILER=resend` or `ses` and a public `APP_URL` (a tunnel
such as `cloudflared tunnel --url http://localhost:8000` works), for a Gmail, an Outlook.com and an
iCloud address:

1. **Invite**: send `Invite::request` for a timed event in `America/New_York` with all three as
   attendees and another address as organizer. Each should show the event card with Yes, Maybe
   and No (Outlook desktop: in the reading pane, or as an `invite.ics` to open; note which).
2. **Answer**: click Yes in each. The organizer's inbox gets a `METHOD:REPLY` that `Reply::parse`
   reads, with `PARTSTAT=ACCEPTED`.
3. **Update**: change the time and send `Invite::request` again (SEQUENCE 1). Each calendar should
   move the event, not add a second one.
4. **Cancel**: send `Invite::cancel`. Each should remove the event or mark it cancelled.
5. **Feed**: subscribe to `url.https()` in Google Calendar (Other calendars, From URL), open
   `url.webcal()` on a Mac and in Outlook desktop, and add `url.https()` in Outlook.com (Add
   calendar, Subscribe from web). Check the name, a repeating event with an exception, an all-day
   event over several days, and a New York event shown at the right local time. Change a booking
   and note how long each takes to show it.
6. **Links**: open each of `google()`, `outlook()`, `office365()` and `yahoo()` signed in, and the
   `ics()` link in Safari and Chrome.

## Testing the crate

Builds go on the T9 drive: `export CARGO_TARGET_DIR=/Volumes/T9/tmp/laravel-calendar-target
TMPDIR=/Volumes/T9/tmp`, `-j2`.

- SQLite: `cargo test --all-features` (unit, `tests/calendar.rs`, `links.rs`, `feeds.rs`,
  `invites.rs`, `occurrences.rs`, `reading.rs`, `ticketing.rs`, `organizations.rs`, and the
  doctests, README's included). `organizations.rs` serves a family's household, a scoped model,
  with laravel-organization's row-level security on; on PostgreSQL its application connects as
  `calendar_app`, a role that's neither a superuser nor `BYPASSRLS`, with
  `ORGANIZATION_REQUIRE_RLS=true`. `occurrences.rs` checks each start against the `rrule` crate
  (a dev-dependency) reading the `RRULE` we write. `GOLDEN=update` rewrites `tests/golden/*.ics`.
- PostgreSQL: `docker run -d --rm --name lcal-pg -e POSTGRES_PASSWORD=password -e POSTGRES_DB=calendar -p 55602:5432 postgres:16-alpine`,
  then `TEST_DATABASE_URL=postgres://postgres:password@127.0.0.1:55602/calendar cargo test --features ticketing,organization,laravel/database-postgres --lib --tests -- --test-threads=4`.
- MySQL: `docker run -d --rm --name lcal-mysql -e MYSQL_ROOT_PASSWORD=password -e MYSQL_DATABASE=calendar -p 33436:3306 mysql:8.4`,
  then the same with `TEST_DATABASE_URL=mysql://root:password@127.0.0.1:33436/calendar` and `laravel/database-mysql`.
- One container at a time. Each test creates `calendar_{pid}_{n}` and drops it.
