# Changelog

## Unreleased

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

### From the security review

- A private feed's token rides in the query string, `/calendar/feeds/feed.ics?token=..&signature=..`,
  since Laravel Rust logs and traces each request's path. `FeedUrl`'s `Debug` leaves out the query.
- `calendar_feed_url()` hands out a new link when `APP_KEY` was rotated without the old key in
  `APP_PREVIOUS_KEYS`, instead of failing on every call.
- `Event::url` keeps only `http://` and `https://` links, so a `javascript:` URL never reaches the
  invite email or the `.ics`.
- A feed leaves out an event it can't write, with a warning naming it, instead of answering 500;
  `to_ics()`, invites and links still fail.
- A repeat on a number no calendar can read (`in_month(13)`, `on_day(40)`, `on_the(99, ..)`,
  `every(0)`, `times(0)`) is `Error::BadRepeat`.
- `parse` and `Reply::parse` refuse components nested more than 16 deep, which overflowed the
  stack, and quote only the start of a line in their errors.
- A private feed of a model keyed by a string, such as `"alice"` with its quotes, shows that row's
  calendar, not `alice`'s.
- Invites turn line breaks in the subject and the attendees' names into spaces, where the mailer
  refused the whole email.
- `VTIMEZONE` lists changes up to 2100 at most, so an event that ends in the year 9999 no longer
  makes it 1.7 MB.
- `Reply::attendee` lowercases ASCII letters only.
