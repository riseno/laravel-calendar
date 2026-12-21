//! The iCalendar model and its writer (RFC 5545), with the parts of RFC 5546 (iTIP) and RFC 7986
//! that invites and feeds use.

use std::collections::BTreeMap;

use laravel::time::civil::DateTime;
use laravel::time::tz::TimeZone;
use laravel::time::{SignedDuration, Span, Timestamp};
use sha2::{Digest, Sha256};

use crate::Error;

mod event;
mod ics;
mod occurrences;
pub(crate) mod parse;
mod read;
mod timezone;
mod windows_zones;

pub use event::{Attendee, Event, EventStatus, EventTime, Frequency, Repeat, Rsvp};
pub use parse::{Component, Property, parse};

use event::{RepeatEnd, to_duration, weekday};
use ics::Line;

const PRODUCT: &str = "-//Laravel Rust//laravel-calendar//EN";

/// A calendar: a name, how often subscribers should look for changes, and events. Return one from
/// a route to serve it as a feed, or write it with [`to_ics`](Self::to_ics).
///
/// ```
/// use laravel::time::{Timestamp, ToSpan};
/// use laravel_calendar::{Calendar, Event};
///
/// let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
/// let ics = Calendar::create("Team")
///     .refresh_interval(1.hour())
///     .event(Event::create("Launch").uid("launch@acme.test").starts_at(starts))
///     .to_ics()?;
///
/// assert!(ics.contains("X-WR-CALNAME:Team\r\n"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Default)]
pub struct Calendar {
    name: Option<String>,
    description: Option<String>,
    refresh_interval: Option<SignedDuration>,
    pub(crate) events: Vec<Event>,
}

/// What an invite adds: the method, when it was sent and its sequence number.
pub(crate) struct Itip {
    pub method: &'static str,
    pub stamp: Timestamp,
    pub sequence: i32,
}

impl Calendar {
    /// A calendar with this name, which subscribers see (`NAME` and `X-WR-CALNAME`).
    ///
    /// ```
    /// let calendar = laravel_calendar::Calendar::create("Team");
    /// ```
    #[must_use]
    pub fn create(name: impl Into<String>) -> Self {
        Self {
            name: Some(name.into()),
            ..Self::default()
        }
    }

    /// What the calendar is (`DESCRIPTION` and `X-WR-CALDESC`).
    ///
    /// ```
    /// let calendar = laravel_calendar::Calendar::create("Team").description("Launches and offsites");
    /// ```
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// How often subscribers should look for changes, such as `1.hour()` (`REFRESH-INTERVAL` and
    /// `X-PUBLISHED-TTL`). Apple Calendar and Outlook read it; Google Calendar keeps its own
    /// schedule, which can take hours.
    ///
    /// ```
    /// use laravel::time::ToSpan;
    ///
    /// let calendar = laravel_calendar::Calendar::create("Team").refresh_interval(1.hour());
    /// ```
    #[must_use]
    pub fn refresh_interval(mut self, every: impl Into<Span>) -> Self {
        self.refresh_interval = Some(to_duration(every.into()));
        self
    }

    /// Adds an event.
    ///
    /// ```
    /// use laravel_calendar::{Calendar, Event};
    ///
    /// let calendar = Calendar::create("Team").event(Event::create("Launch"));
    /// ```
    #[must_use]
    pub fn event(mut self, event: Event) -> Self {
        self.events.push(event);
        self
    }

    /// Adds events, such as one for each of your models.
    ///
    /// ```
    /// use laravel_calendar::{Calendar, Event};
    ///
    /// let titles = ["Launch", "Retro"];
    /// let calendar = Calendar::create("Team").events(titles.map(Event::create));
    /// ```
    #[must_use]
    pub fn events(mut self, events: impl IntoIterator<Item = Event>) -> Self {
        self.events.extend(events);
        self
    }

    /// The calendar as iCalendar text: CRLF line endings, lines folded at 75 octets, text
    /// escaped, and a `VTIMEZONE` for each time zone the events use.
    ///
    /// ```
    /// use laravel::time::Timestamp;
    /// use laravel_calendar::{Calendar, Event};
    ///
    /// let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
    /// let ics = Calendar::create("Team").event(Event::create("Launch").starts_at(starts)).to_ics()?;
    /// assert!(ics.starts_with("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when an event has no start, ends before it starts, or starts on a date and ends at a
    /// time (or the other way round). The error names the event.
    pub fn to_ics(&self) -> Result<String, Error> {
        self.render(None)
    }

    pub(crate) fn render(&self, itip: Option<&Itip>) -> Result<String, Error> {
        let mut lines = vec![
            "BEGIN:VCALENDAR".to_owned(),
            "VERSION:2.0".to_owned(),
            Line::new("PRODID").text(PRODUCT),
            "CALSCALE:GREGORIAN".to_owned(),
        ];
        if let Some(itip) = itip {
            lines.push(Line::new("METHOD").value(itip.method));
        }
        if let Some(name) = &self.name {
            lines.push(Line::new("NAME").text(name));
            lines.push(Line::new("X-WR-CALNAME").text(name));
        }
        if let Some(description) = &self.description {
            lines.push(Line::new("DESCRIPTION").text(description));
            lines.push(Line::new("X-WR-CALDESC").text(description));
        }
        if let Some(every) = self.refresh_interval {
            let every = ics::duration(every);
            lines.push(
                Line::new("REFRESH-INTERVAL")
                    .param("VALUE", "DURATION")
                    .value(&every),
            );
            lines.push(Line::new("X-PUBLISHED-TTL").value(&every));
        }

        let mut events = Vec::new();
        let mut zones: BTreeMap<String, (TimeZone, Timestamp, Timestamp)> = BTreeMap::new();
        for event in &self.events {
            events.extend(event_lines(event, itip)?);
            for (name, tz, from, until) in zones_of(event) {
                let span = zones.entry(name).or_insert((tz, from, until));
                span.1 = span.1.min(from);
                span.2 = span.2.max(until);
            }
        }
        for (name, (tz, from, until)) in &zones {
            timezone::lines(name, tz, *from, *until, &mut lines);
        }
        lines.extend(events);
        lines.push("END:VCALENDAR".to_owned());

        let mut out = String::new();
        for line in &lines {
            ics::fold_into(&mut out, line);
        }
        Ok(out)
    }
}

/// What makes two versions of an event different for its sequence number: everything but when it
/// was sent, its sequence and its attendees, whose list and answers change without the event
/// changing.
pub(crate) fn fingerprint(event: &Event) -> Result<String, Error> {
    let mut hash = Sha256::new();
    for line in event_lines(event, None)? {
        if !line.starts_with("DTSTAMP") && !line.starts_with("ATTENDEE") {
            hash.update(line.as_bytes());
            hash.update(b"\n");
        }
    }
    Ok(hex::encode(hash.finalize()))
}

/// The event's UID, or a stable one from its title and start at the application's domain.
pub(crate) fn uid_of(event: &Event) -> String {
    event.uid.clone().unwrap_or_else(|| {
        let start = event
            .starts
            .as_ref()
            .map(|at| ics::utc(at.timestamp()))
            .unwrap_or_default();
        let hash = Sha256::digest(format!("{}\n{start}", event.title));
        format!(
            "{}@{}",
            &hex::encode(hash)[..32],
            crate::config::uid_domain()
        )
    })
}

/// Whether the event can be written: a start, an end of the same kind after it, a repeat with
/// numbers calendars can read, and a URL that's a web page.
pub(crate) fn check(event: &Event) -> Result<(), Error> {
    let title = || event.title.clone();
    let starts = event
        .starts
        .as_ref()
        .ok_or_else(|| Error::NoStart { event: title() })?;
    if let Some(ends) = &event.ends {
        if matches!(starts, EventTime::Date(_)) != matches!(ends, EventTime::Date(_)) {
            return Err(Error::MixedTimes { event: title() });
        }
        if ends.timestamp() < starts.timestamp() {
            return Err(Error::EndsBeforeStart { event: title() });
        }
    }
    if let Some(url) = &event.url {
        let web = ["http://", "https://"].iter().any(|scheme| {
            url.get(..scheme.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
        });
        if !web {
            return Err(Error::BadUrl {
                event: title(),
                url: url.clone(),
            });
        }
    }
    let Some(repeat) = &event.repeat else {
        return Ok(());
    };
    let bad = |part, value: i64, range| Error::BadRepeat {
        event: title(),
        part,
        value,
        range,
    };
    if repeat.interval == 0 {
        return Err(bad("every", 0, "1 or more"));
    }
    if let Some(RepeatEnd::Times(0)) = repeat.end {
        return Err(bad("times", 0, "1 or more"));
    }
    if let Some(month) = repeat.month.filter(|month| !(1..=12).contains(month)) {
        return Err(bad("in_month", month.into(), "a month from 1 to 12"));
    }
    if let Some(day) = repeat
        .month_day
        .filter(|day| !(1..=31).contains(&day.unsigned_abs()))
    {
        return Err(bad(
            "on_day",
            day.into(),
            "a day from 1 to 31, or -1 to -31 from the end",
        ));
    }
    if let Some((nth, _)) = repeat.days.iter().find(|(nth, _)| nth.unsigned_abs() > 53) {
        return Err(bad(
            "on_the",
            (*nth).into(),
            "a number from 1 to 53, or -1 to -53 from the end",
        ));
    }
    Ok(())
}

fn event_lines(event: &Event, itip: Option<&Itip>) -> Result<Vec<String>, Error> {
    check(event)?;
    let starts = event.starts.as_ref().expect("checked");

    let mut lines = vec![
        "BEGIN:VEVENT".to_owned(),
        Line::new("UID").text(&uid_of(event)),
    ];
    let stamp = itip.map_or_else(
        || event.updated_at.unwrap_or_else(|| starts.timestamp()),
        |itip| itip.stamp,
    );
    lines.push(Line::new("DTSTAMP").value(&ics::utc(stamp)));
    if let Some(itip) = itip {
        lines.push(Line::new("SEQUENCE").value(&itip.sequence.to_string()));
    }
    lines.push(time_line("DTSTART", starts));
    match (starts, &event.ends) {
        (EventTime::Date(_), ends) => {
            let EventTime::Date(last) = ends.as_ref().unwrap_or(starts) else {
                unreachable!("checked above")
            };
            let after = last.tomorrow().unwrap_or(*last);
            lines.push(time_line("DTEND", &EventTime::Date(after)));
        }
        (_, Some(ends)) => lines.push(time_line("DTEND", ends)),
        (_, None) => {}
    }
    if let Some(repeat) = &event.repeat {
        lines.push(Line::new("RRULE").value(&rrule(repeat, starts)));
    }
    for except in &event.except {
        lines.push(time_line("EXDATE", &like(starts, except)));
    }
    lines.push(Line::new("SUMMARY").text(&event.title));
    if let Some(description) = &event.description {
        lines.push(Line::new("DESCRIPTION").text(description));
    }
    if let Some(location) = &event.location {
        lines.push(Line::new("LOCATION").text(location));
    }
    if let Some(url) = &event.url {
        lines.push(Line::new("URL").value(url));
    }
    if let Some(organizer) = &event.organizer {
        let mut line = Line::new("ORGANIZER");
        if let Some(name) = organizer.name() {
            line = line.param("CN", name);
        }
        lines.push(line.value(&format!("mailto:{}", organizer.email())));
    }
    for attendee in &event.attendees {
        let role = if attendee.optional {
            "OPT-PARTICIPANT"
        } else {
            "REQ-PARTICIPANT"
        };
        let mut line = Line::new("ATTENDEE")
            .param("CUTYPE", "INDIVIDUAL")
            .param("ROLE", role)
            .param("PARTSTAT", attendee.rsvp.as_str());
        if attendee.rsvp == Rsvp::NeedsAction {
            line = line.param("RSVP", "TRUE");
        }
        if let Some(name) = attendee.address.name() {
            line = line.param("CN", name);
        }
        lines.push(line.value(&format!("mailto:{}", attendee.address.email())));
    }
    if let Some(status) = event.status {
        lines.push(Line::new("STATUS").value(status.as_str()));
    }
    if !event.categories.is_empty() {
        lines.push(Line::new("CATEGORIES").texts(event.categories.iter().map(String::as_str)));
    }
    if let Some(updated_at) = event.updated_at {
        lines.push(Line::new("LAST-MODIFIED").value(&ics::utc(updated_at)));
    }
    for before in &event.alarms {
        lines.extend([
            "BEGIN:VALARM".to_owned(),
            "ACTION:DISPLAY".to_owned(),
            Line::new("DESCRIPTION").text(&event.title),
            Line::new("TRIGGER").value(&ics::duration(-*before)),
            "END:VALARM".to_owned(),
        ]);
    }
    lines.push("END:VEVENT".to_owned());
    Ok(lines)
}

fn time_line(name: &str, at: &EventTime) -> String {
    match (at, at.zone()) {
        (EventTime::Date(day), _) => Line::new(name)
            .param("VALUE", "DATE")
            .value(&ics::date(*day)),
        (EventTime::Zoned(at), Some(zone)) => Line::new(name)
            .param("TZID", zone)
            .value(&ics::local(at.datetime())),
        (at, _) => Line::new(name).value(&ics::utc(at.timestamp())),
    }
}

/// `at` in the form of `start`: the same zone, or a day, or, for a date given to a timed event,
/// that day at the start's time of day.
fn like(start: &EventTime, at: &EventTime) -> EventTime {
    match (start, at) {
        (EventTime::Date(_), EventTime::Utc(at)) => {
            EventTime::Date(at.to_zoned_datetime(TimeZone::UTC).date())
        }
        (EventTime::Date(_), EventTime::Zoned(at)) => EventTime::Date(at.date()),
        (EventTime::Utc(start), EventTime::Date(day)) => {
            let time = start.to_zoned_datetime(TimeZone::UTC).time();
            EventTime::Utc(at_in(DateTime::from_parts(*day, time), &TimeZone::UTC))
        }
        (EventTime::Zoned(start), EventTime::Date(day)) => EventTime::Utc(at_in(
            DateTime::from_parts(*day, start.time()),
            start.time_zone(),
        ))
        .in_zone_of(start),
        (EventTime::Zoned(start), at) => EventTime::Utc(at.timestamp()).in_zone_of(start),
        (EventTime::Utc(_), at) => EventTime::Utc(at.timestamp()),
        (EventTime::Date(_), at @ EventTime::Date(_)) => at.clone(),
    }
}

impl EventTime {
    fn in_zone_of(self, start: &laravel::time::ZonedDateTime) -> Self {
        Self::Zoned(
            self.timestamp()
                .to_zoned_datetime(start.time_zone().clone()),
        )
    }
}

fn at_in(at: DateTime, tz: &TimeZone) -> Timestamp {
    at.to_zoned_datetime(tz.clone())
        .map_or(Timestamp::UNIX_EPOCH, |at| at.timestamp())
}

/// The event's `RRULE` line, for Google's `recur` link parameter.
pub(crate) fn rrule_line(event: &Event) -> Option<String> {
    let (repeat, start) = event.repeat.as_ref().zip(event.starts.as_ref())?;
    Some(format!("RRULE:{}", rrule(repeat, start)))
}

fn rrule(repeat: &Repeat, start: &EventTime) -> String {
    let mut rule = format!("FREQ={}", repeat.frequency);
    if repeat.interval > 1 {
        rule.push_str(&format!(";INTERVAL={}", repeat.interval));
    }
    match &repeat.end {
        Some(RepeatEnd::Times(n)) => rule.push_str(&format!(";COUNT={n}")),
        Some(RepeatEnd::Until(until)) => {
            rule.push_str(&format!(";UNTIL={}", until_value(start, until)))
        }
        None => {}
    }
    if let Some(month) = repeat.month {
        rule.push_str(&format!(";BYMONTH={month}"));
    }
    if !repeat.days.is_empty() {
        let days: Vec<String> = repeat
            .days
            .iter()
            .map(|(nth, day)| match nth {
                0 => weekday(*day).to_owned(),
                nth => format!("{nth}{}", weekday(*day)),
            })
            .collect();
        rule.push_str(&format!(";BYDAY={}", days.join(",")));
    }
    if let Some(day) = repeat.month_day {
        rule.push_str(&format!(";BYMONTHDAY={day}"));
    }
    rule
}

fn until_value(start: &EventTime, until: &EventTime) -> String {
    match until_at(start, until) {
        EventTime::Date(day) => ics::date(day),
        other => ics::utc(other.timestamp()),
    }
}

/// UNTIL is a date for an all-day event and a UTC time otherwise (§3.3.10). A date given to a
/// timed event keeps that day's occurrence: the end of the day in the start's zone.
fn until_at(start: &EventTime, until: &EventTime) -> EventTime {
    match (start, until) {
        (EventTime::Date(_), until) => like(start, until),
        (start, EventTime::Date(day)) => {
            let tz = match start {
                EventTime::Zoned(start) => start.time_zone().clone(),
                _ => TimeZone::UTC,
            };
            let end_of_day =
                DateTime::from_parts(*day, laravel::time::civil::Time::constant(23, 59, 59, 0));
            EventTime::Utc(at_in(end_of_day, &tz))
        }
        (_, until) => EventTime::Utc(until.timestamp()),
    }
}

/// The zones an event's times are in, each with the span it needs.
fn zones_of(event: &Event) -> Vec<(String, TimeZone, Timestamp, Timestamp)> {
    let Some(starts) = &event.starts else {
        return Vec::new();
    };
    let mut until = event.ends.as_ref().unwrap_or(starts).timestamp();
    if let Some(Repeat {
        end: Some(RepeatEnd::Until(end)),
        ..
    }) = &event.repeat
    {
        until = until.max(end.timestamp());
    }
    let from = starts.timestamp();
    // Exceptions are written in the start's zone.
    [Some(starts), event.ends.as_ref()]
        .into_iter()
        .flatten()
        .filter_map(|at| {
            let name = at.zone()?;
            let EventTime::Zoned(zoned) = at else {
                return None;
            };
            Some((
                name.to_owned(),
                zoned.time_zone().clone(),
                from.min(at.timestamp()),
                until.max(at.timestamp()),
            ))
        })
        .collect()
}
