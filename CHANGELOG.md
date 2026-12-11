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
