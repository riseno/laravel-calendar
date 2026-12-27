# Changelog

## 0.4.0

Released on 2026-12-27.

- Laravel Rust 0.7.0 support (`laravel-rust =0.7.0`), with laravel-ticketing 0.5 for the `ticketing` feature and laravel-organization 0.6 for the `organization` feature. 0.3 is for laravel-rust 0.5. No forced changes to the public API.

Upgrading: no migrations.

## 0.3.1

Released on 2026-12-23.

- The `organization` feature, with laravel-organization 0.5: a private feed's link keeps the
  organization it was made in, and the feed route reads the owner and calls `calendar_feed`
  inside that organization (`organization.execute`), so a feed per team or home works under
  laravel-organization's guard and required row-level security. It answered 500 before, as the
  owner was read outside any organization. `CalendarServiceProvider::scoped_feed::<M>()` serves a
  `#[belongs_to_organization]` model's feeds and reads the row with `M::scoped()`, so another
  organization's row is a 404, on every database; a link to one made outside any organization is
  `NoCurrentOrganization`. A `feed::<M>()` link made inside an organization is read inside it, one
  link per organization. A trashed or deleted organization's feeds answer 404 and a suspended
  one's 403, as `InOrganization` refuses a job, and a purge deletes its links. The token is looked
  up on the central database.

Upgrading: one migration adds `organization_id` to `calendar_feed_tokens` (`0` for the links
there, which work as before) and makes its unique key (`owner_type`, `owner_id`,
`organization_id`): run `migrate`.

## 0.3.0

Released on 2026-12-23.

- Laravel Rust 0.5.0 support (`laravel-rust =0.5.0`), and laravel-ticketing 0.4 for the `ticketing` feature. 0.2 is for laravel-rust 0.4. No forced changes to the public API.
- The one write outside a transaction (replacing a feed token that can no longer be decrypted) is a delete by token, so a repeat after a dropped connection changes nothing; the insert runs in a transaction.

Upgrading: no migrations.

## 0.2.2

Released on 2026-12-21.

- `Repeat` reads back: `frequency()` (the new `Frequency`), `interval()`, `count()`, `until_at()`,
  `days()`, `month_day()` and `month()`, for an app mapping a rule from `Component::repeat()` to its
  own setting (`until_at`, as `until` is the builder). `Repeat` is now `PartialEq`.

## 0.2.1

Released on 2026-12-21.

- `Event::next_after(timestamp)` is when an event next starts, for reminders, and
  `Event::occurrences_after(timestamp)` each start after it: daily to yearly repeats with
  `every`, `on`, `on_the`, `on_day`, `in_month`, `times`, `until` and `except`, as RFC 5545
  counts them. A zoned event keeps its time on the clock across daylight saving; a time the
  clocks skip takes the offset from before the change (02:30 on the morning New York springs
  forward is 03:30 EDT), as RFC 5545 §3.3.5 reads it. A repeat that started years ago starts near
  the time asked about.
- `Event::all_day_in(zone)`: an all-day event's days start at midnight in that zone, such as a
  family's, as its clocks go, instead of at midnight UTC, for `next_after` and
  `occurrences_after`. Calendar files and links are unchanged, as a date has no zone there.
- `Component::starts_at()`, `ends_at()`, `repeat()` and `except()` read an event's `DTSTART`,
  `DTEND` or `DURATION`, `RRULE` and `EXDATE` back into what `Event` takes, such as an invite
  from Google Calendar, Outlook or Apple Calendar. Outlook's Windows zone names (`GMT Standard
  Time`, and Exchange 2010's `(UTC-05:00) Eastern Time (US & Canada)`) are read as the IANA zones
  CLDR maps them to.
- `Error::Unsupported` (422): text that is iCalendar but holds something an `Event` can't, such as
  a repeat every hour, `BYSETPOS` over several days, a floating time or an unknown zone.
- On MySQL, servers making a user's first feed link at the same moment could deadlock and answer
  500; `calendar_feed_url()` now tries the insert again, in a transaction retried on deadlocks.

Upgrading: no migrations. `Error` is `#[non_exhaustive]`, so the new `Unsupported` variant only
matters to a `match` that lists every variant and answers 500 or 422 for the rest.

## 0.2.0

Released on 2026-12-20.

- Moves to laravel-rust 0.4.0 (`=0.4.0`); the optional `ticketing` feature now uses
  laravel-ticketing 0.3. laravel-calendar 0.1 is for laravel-rust 0.3.
- No change to the crate's API, and nothing in the code needed changing.

## 0.1.1

Released on 2026-12-12.

- `ticketing::send_updates` and the ticketing listeners read the holders, their users, tickets
  and ticket types 500 holders at a time, and number each batch's invites in one transaction: an
  update to an event's 1,000 holders took 12,001 queries and now takes 21, and the queries no
  longer grow with the holders. On MySQL, a stored invite uid that differs from the event's only in case or
  accents no longer counts as already invited, as on PostgreSQL and SQLite.

## 0.1.0

Calendars for Laravel Rust: iCalendar feeds people subscribe to, private signed feed links, email
invites with updates and cancellations that Gmail and Outlook can accept, and add-to-calendar links.

- Calendars: events with UTC, zoned (with `VTIMEZONE` from the IANA database) and all-day times,
  repeats (`RRULE`, `EXDATE`), location, URL, description, organizer, attendees, alarms, status
  and categories, written as RFC 5545 says, with text escaped and lines folded.
- Add-to-calendar links for Google, Outlook.com, Microsoft 365, Yahoo and `.ics`.
- Feeds: `route.calendar(..)` serves a `Calendar` as `text/calendar` with an ETag; `CalendarFeed`
  gives each row of a model a private, signed, revocable link, its token stored hashed and
  encrypted.
- Invites: `Invite::request` and `Invite::cancel` email the attendees an iTIP request or
  cancellation, its `SEQUENCE` kept in the database so updates from any server are newer;
  `Reply::parse` reads the answers; `InviteAssertions` for tests.
- laravel-ticketing (feature `ticketing`): an entry per holder per event in the ticket email and
  the buyer's feed, updated and cancelled as tickets move and orders are refunded or cancelled.
- Events are checked before they are written: `event.validate()` tells a form what is wrong, and
  a start after the end, a mixed date and time, a repeat on a number no calendar can read and a URL
  that isn't `http://` or `https://` are errors (422), where a feed leaves out the one event it
  can't write, with a warning, instead of answering 500.
- Text, parameters and URLs are escaped and quoted, and lines folded at 75 octets, so no title or
  name can add a property; `parse` and `Reply::parse` refuse components nested more than 16 deep.
- A private feed's link is `/calendar/feeds/feed.ics?token=..&signature=..`: the token is in the
  query string since Laravel Rust logs paths, and `route.calendar(..)` starts no session and sets
  no cookie. A rotated `APP_KEY` keeps links when its old key is in `APP_PREVIOUS_KEYS`.
- `Event::uid_for(&model)` gives a row its uid at `CALENDAR_UID_DOMAIN`, or else `APP_URL`'s host;
  in production the application doesn't start until `APP_URL` is its public URL.
- `Rsvp` is a model column, a form field and JSON as `accepted` and so on.
