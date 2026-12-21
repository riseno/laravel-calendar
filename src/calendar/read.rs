//! An event's times and repeat read back from iCalendar text, such as an invite from Google
//! Calendar, Outlook or Apple Calendar, in the terms an [`Event`](crate::Event) is built with.

use laravel::time::civil::{Date, DateTime, Weekday};
use laravel::time::tz::{self, TimeZone};
use laravel::time::{Span, Timestamp};

use super::event::weekday;
use super::parse::short;
use super::windows_zones::WINDOWS_ZONES;
use super::{Component, EventTime, Property, Repeat};
use crate::Error;

impl Component {
    /// When the event starts (`DTSTART`), for [`Event::starts_at`](crate::Event::starts_at): a
    /// date for an all-day event, a UTC time (`Z`), or a time in its `TZID`'s zone. A `TZID` can
    /// be an IANA name, or a Windows name as Outlook writes them (`GMT Standard Time`, or
    /// `(UTC+00:00) Dublin, Edinburgh, Lisbon, London`), read as CLDR maps it to IANA's.
    ///
    /// ```
    /// use laravel::time::civil::date;
    /// use laravel_calendar::EventTime;
    ///
    /// let calendar = laravel_calendar::parse(
    ///     "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART;TZID=W. Europe Standard Time:20270112T170000\r\n\
    ///      END:VEVENT\r\nEND:VCALENDAR\r\n",
    /// )?;
    /// let EventTime::Zoned(starts) = calendar.events()[0].starts_at()? else { panic!() };
    ///
    /// assert_eq!(starts.to_string(), "2027-01-12T17:00:00+01:00[Europe/Berlin]");
    /// # Ok::<(), laravel_calendar::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// `Error::Parse` without a `DTSTART` or with one that isn't a date or a time, and
    /// `Error::Unsupported` for a time without a zone (a floating time) or in a zone that is
    /// neither IANA's nor Windows'.
    pub fn starts_at(&self) -> Result<EventTime, Error> {
        let start = self
            .all("DTSTART")
            .next()
            .ok_or_else(|| malformed("its event has no DTSTART".to_owned()))?;
        time(start, &start.value)
    }

    /// When the event ends, for [`Event::ends_at`](crate::Event::ends_at): `DTEND`, or the start
    /// plus `DURATION`. An all-day event's is its last day, the day before its `DTEND`; without
    /// either, a timed event ends when it starts and an all-day event lasts its day.
    ///
    /// ```
    /// use laravel::time::civil::date;
    /// use laravel_calendar::EventTime;
    ///
    /// let calendar = laravel_calendar::parse(
    ///     "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20261224\r\nDTEND;VALUE=DATE:20261227\r\n\
    ///      END:VEVENT\r\nEND:VCALENDAR\r\n",
    /// )?;
    ///
    /// assert_eq!(calendar.events()[0].ends_at()?, EventTime::Date(date(2026, 12, 26)));
    /// # Ok::<(), laravel_calendar::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As [`starts_at`](Self::starts_at), for `DTSTART` and `DTEND`, and `Error::Parse` for a
    /// `DURATION` that isn't one.
    pub fn ends_at(&self) -> Result<EventTime, Error> {
        let starts = self.starts_at()?;
        let ends = if let Some(end) = self.all("DTEND").next() {
            time(end, &end.value)?
        } else if let Some(duration) = self.get("DURATION") {
            plus(&starts, duration)?
        } else {
            starts.clone()
        };
        Ok(match (starts, ends) {
            (EventTime::Date(first), EventTime::Date(after)) => {
                EventTime::Date(after.yesterday().unwrap_or(after).max(first))
            }
            (_, ends) => ends,
        })
    }

    /// How the event repeats (`RRULE`), for [`Event::repeat`](crate::Event::repeat); `None` when
    /// it doesn't. A rule part a [`Repeat`] can't hold is an error, rather than a broader or
    /// narrower repeat; numbers out of range are left to [`Event::validate`](crate::Event::validate).
    ///
    /// ```
    /// let calendar = laravel_calendar::parse(
    ///     "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART:20270112T170000Z\r\n\
    ///      RRULE:FREQ=WEEKLY;UNTIL=20270330T170000Z;INTERVAL=2;BYDAY=TU;WKST=SU\r\n\
    ///      END:VEVENT\r\nEND:VCALENDAR\r\n",
    /// )?;
    ///
    /// assert!(calendar.events()[0].repeat()?.is_some());
    /// # Ok::<(), laravel_calendar::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` for more than one `RRULE`, a repeat more often than daily, `BYHOUR`,
    /// `BYWEEKNO`, `BYYEARDAY` or other parts a `Repeat` has no method for, more than one
    /// `BYMONTH` or `BYMONTHDAY`, `BYSETPOS` other than on one weekday (`BYDAY=FR;BYSETPOS=-1` is
    /// `.on_the(-1, Weekday::Friday)`), and a `WKST` that changes which weeks a repeat every few
    /// weeks falls in. `Error::Parse` for a rule that isn't one.
    pub fn repeat(&self) -> Result<Option<Repeat>, Error> {
        let mut rules = self.all("RRULE");
        let Some(rule) = rules.next() else {
            return Ok(None);
        };
        if rules.next().is_some() {
            return Err(unsupported("it has more than one RRULE".to_owned()));
        }
        let start = self.all("DTSTART").next();
        let starts = self.starts_at()?;
        let bad = || malformed(format!("its RRULE `{}` isn't a rule", short(&rule.value)));
        let parts: Vec<(String, &str)> = rule
            .value
            .split(';')
            .filter(|part| !part.trim().is_empty())
            .map(|part| {
                let (name, value) = part.split_once('=').ok_or_else(bad)?;
                Ok((name.trim().to_ascii_uppercase(), value.trim()))
            })
            .collect::<Result<_, Error>>()?;
        let frequency = parts
            .iter()
            .find(|(name, _)| name == "FREQ")
            .map(|(_, value)| value.to_ascii_uppercase());
        let mut repeat = match frequency.as_deref() {
            Some("DAILY") => Repeat::daily(),
            Some("WEEKLY") => Repeat::weekly(),
            Some("MONTHLY") => Repeat::monthly(),
            Some("YEARLY") => Repeat::yearly(),
            Some(other) => {
                return Err(unsupported(format!(
                    "it repeats {}, more often than daily, which a Repeat can't hold",
                    short(other)
                )));
            }
            None => return Err(bad()),
        };
        let (mut position, mut week_start) = (None, Weekday::Monday);
        for (name, value) in &parts {
            let number = || value.parse::<u32>().map_err(|_| bad());
            let one = || -> Result<i8, Error> {
                if value.contains(',') {
                    return Err(unsupported(format!(
                        "its RRULE has {name}={}, more than one, which a Repeat can't hold",
                        short(value)
                    )));
                }
                value.parse().map_err(|_| bad())
            };
            repeat = match name.as_str() {
                "FREQ" => repeat,
                "INTERVAL" => repeat.every(number()?),
                "COUNT" => repeat.times(number()?),
                "UNTIL" => repeat.until(time_value(
                    value,
                    start.and_then(|start| start.param("TZID")),
                    "UNTIL",
                )?),
                "BYMONTH" => repeat.in_month(one()?),
                "BYMONTHDAY" => repeat.on_day(one()?),
                "BYDAY" => {
                    for day in value.split(',') {
                        let (nth, day) = by_day(day).ok_or_else(bad)?;
                        repeat = if nth == 0 {
                            repeat.on([day])
                        } else {
                            repeat.on_the(nth, day)
                        };
                    }
                    repeat
                }
                "BYSETPOS" => {
                    position = Some(one()?);
                    repeat
                }
                "WKST" => {
                    week_start = day_named(value).ok_or_else(bad)?;
                    repeat
                }
                other => {
                    return Err(unsupported(format!(
                        "its RRULE has {}, which a Repeat can't hold",
                        short(other)
                    )));
                }
            };
        }
        // The nth of the month's (or year's) Fridays is BYDAY=nFR.
        if let Some(nth) = position {
            let by_month = matches!(repeat.frequency, "MONTHLY" | "YEARLY");
            match repeat.days.as_mut_slice() {
                [(every, _)] if *every == 0 && by_month && repeat.month_day.is_none() => {
                    *every = nth;
                }
                _ => {
                    return Err(unsupported(format!(
                        "its RRULE has BYSETPOS={nth} on {}, which a Repeat can't hold",
                        short(&rule.value)
                    )));
                }
            }
        }
        // Weeks that start on another day group the days differently, every few weeks.
        let offset = week_start.to_monday_zero_offset();
        let days = repeat
            .days
            .iter()
            .map(|(_, day)| *day)
            .chain([starts.local().date().weekday()]);
        let (before, after) = days.fold((false, false), |(before, after), day| {
            let early = day.to_monday_zero_offset() < offset;
            (before || early, after || !early)
        });
        if repeat.frequency == "WEEKLY" && repeat.interval > 1 && offset > 0 && before && after {
            return Err(unsupported(format!(
                "its weeks start on {} (WKST), which changes which weeks it repeats in, and a Repeat's weeks start on Monday",
                weekday(week_start)
            )));
        }
        Ok(Some(repeat))
    }

    /// The occurrences the event leaves out (`EXDATE`), for [`Event::except`](crate::Event::except).
    ///
    /// ```
    /// let calendar = laravel_calendar::parse(
    ///     "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20270114\r\nRRULE:FREQ=WEEKLY\r\n\
    ///      EXDATE;VALUE=DATE:20270128,20270211\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    /// )?;
    ///
    /// assert_eq!(calendar.events()[0].except()?.len(), 2);
    /// # Ok::<(), laravel_calendar::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// As [`starts_at`](Self::starts_at), for each of them.
    pub fn except(&self) -> Result<Vec<EventTime>, Error> {
        self.all("EXDATE")
            .flat_map(|property| property.value.split(',').map(|value| time(property, value)))
            .collect()
    }
}

/// A `DATE` or `DATE-TIME` value of the property (§3.3.4, §3.3.5).
fn time(property: &Property, value: &str) -> Result<EventTime, Error> {
    let date = property
        .param("VALUE")
        .is_some_and(|value| value.eq_ignore_ascii_case("DATE"));
    let value = value.trim();
    if date && value.len() != 8 {
        return Err(malformed(format!(
            "its {} `{}` isn't a date",
            property.name,
            short(value)
        )));
    }
    time_value(value, property.param("TZID"), &property.name)
}

/// A date, a UTC time (`Z`), or a time in the zone `tzid` names.
fn time_value(value: &str, tzid: Option<&str>, name: &str) -> Result<EventTime, Error> {
    let bad = || {
        malformed(format!(
            "its {name} `{}` isn't a date or a time",
            short(value)
        ))
    };
    if value.len() == 8 {
        return value
            .parse::<Date>()
            .map(EventTime::Date)
            .map_err(|_| bad());
    }
    if value.ends_with(['Z', 'z']) {
        return value
            .parse::<Timestamp>()
            .map(EventTime::Utc)
            .map_err(|_| bad());
    }
    let at: DateTime = value.parse().map_err(|_| bad())?;
    let tzid =
        tzid.ok_or_else(|| unsupported(format!("its {name} has no time zone (a floating time)")))?;
    let zone = zone(tzid).ok_or_else(|| {
        unsupported(format!(
            "its {name} is in `{}`, which is neither an IANA nor a Windows time zone",
            short(tzid)
        ))
    })?;
    at.to_zoned_datetime(zone)
        .map(EventTime::Zoned)
        .map_err(|_| bad())
}

/// The zone a `TZID` names: an IANA name, also at the end of a globally unique one
/// (`/mozilla.org/20050126_1/Europe/London`), a Windows name (`GMT Standard Time`), or a Windows
/// display name after its offset (`(UTC+00:00) Dublin, Edinburgh, Lisbon, London`).
fn zone(tzid: &str) -> Option<TimeZone> {
    let tzid = tzid.trim();
    let db = tz::db();
    let names = std::iter::once(tzid).chain(tzid.match_indices('/').map(|(i, _)| &tzid[i + 1..]));
    if let Some(zone) = names
        .filter(|name| !name.is_empty())
        .find_map(|name| db.get(name).ok())
    {
        return Some(zone);
    }
    let shown = tzid
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(')'))
        .map(|(_, name)| name.trim());
    WINDOWS_ZONES
        .iter()
        .find(|(windows, display, _)| {
            windows.eq_ignore_ascii_case(tzid)
                || shown.is_some_and(|shown| display.eq_ignore_ascii_case(shown))
        })
        .and_then(|(_, _, iana)| db.get(iana).ok())
}

/// The start plus a `DURATION` (§3.3.6): days on the calendar, hours on the clock.
fn plus(starts: &EventTime, duration: &str) -> Result<EventTime, Error> {
    let bad = || {
        malformed(format!(
            "its DURATION `{}` isn't a duration",
            short(duration)
        ))
    };
    let span: Span = duration.trim().parse().map_err(|_| bad())?;
    match starts {
        EventTime::Date(day) => day.checked_add(span).map(EventTime::Date),
        EventTime::Zoned(at) => at.checked_add(span).map(EventTime::Zoned),
        EventTime::Utc(at) => at
            .to_zoned_datetime(TimeZone::UTC)
            .checked_add(span)
            .map(|at| EventTime::Utc(at.timestamp())),
    }
    .map_err(|_| bad())
}

/// `MO`, `-1FR` or `+2TU`: the nth (0 for every one) and the weekday.
fn by_day(text: &str) -> Option<(i8, Weekday)> {
    let text = text.trim();
    let split = text.len().checked_sub(2)?;
    let (nth, day) = (text.get(..split)?, text.get(split..)?);
    let nth = if nth.is_empty() { 0 } else { nth.parse().ok()? };
    Some((nth, day_named(day)?))
}

fn day_named(code: &str) -> Option<Weekday> {
    Weekday::Monday
        .cycle_forward()
        .take(7)
        .find(|day| weekday(*day).eq_ignore_ascii_case(code.trim()))
}

fn malformed(reason: String) -> Error {
    Error::Parse { reason }
}

fn unsupported(reason: String) -> Error {
    Error::Unsupported { reason }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_windows_zone_and_display_name_is_a_zone_jiff_knows() {
        let name =
            |zone: Option<TimeZone>| zone.and_then(|zone| zone.iana_name().map(str::to_owned));
        for (windows, display, iana) in WINDOWS_ZONES {
            let expected = name(tz::db().get(iana).ok());
            assert!(expected.is_some(), "{iana}");
            // `UTC` is an IANA name too.
            assert!(zone(windows).is_some(), "{windows}");
            assert_eq!(
                name(zone(&format!("(UTC+01:00) {display}"))),
                expected,
                "{display}"
            );
        }
    }
}
