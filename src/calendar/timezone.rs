//! `VTIMEZONE` components (RFC 5545 §3.6.5) from the IANA database that Jiff bundles.
//!
//! Each zone gets the offset in effect when its first event starts and every change until its
//! last event ends (at least a year), as spatie/icalendar-generator and eluceo/ical write them.
//! The last daylight and standard changes also get a yearly `RRULE` when the next year's change
//! falls on the same rule, as Google Calendar exports them, so repeating events with no end and
//! Outlook, which builds its zone from the rule, keep the right offsets. Google Calendar and
//! Apple Calendar read the IANA name in `TZID` and don't need the component.

use std::fmt;

use laravel::time::civil::{DateTime, Time, Weekday};
use laravel::time::tz::{Offset, TimeZone};
use laravel::time::{SignedDuration, Timestamp};

use super::event::weekday;
use super::ics::{self, Line};

const SECOND: SignedDuration = SignedDuration::from_secs(1);
const YEAR: SignedDuration = SignedDuration::from_hours(366 * 24);
const WEEK: SignedDuration = SignedDuration::from_hours(7 * 24);
/// 2100-01-01. Past the last change the IANA database predicts (Morocco's, in 2087) every zone
/// that still changes keeps a yearly rule, which the last change of each kind carries on with. So
/// no change is listed past it, and an event that ends in the year 9999 can't make the component
/// megabytes long.
const HORIZON: Timestamp = Timestamp::constant(4_102_444_800, 0);

/// The `VTIMEZONE` lines for zone `name` over `from..=until`.
pub(crate) fn lines(
    name: &str,
    tz: &TimeZone,
    from: Timestamp,
    until: Timestamp,
    out: &mut Vec<String>,
) {
    let end = until
        .min(HORIZON)
        .max(from.saturating_add(YEAR).unwrap_or(until));
    let mut changes: Vec<_> = tz
        .preceding(from.saturating_add(SECOND).unwrap_or(from))
        .take(1)
        .collect();
    let start = changes.first().map_or(from, |change| change.timestamp());
    changes.extend(
        tz.following(start)
            .take_while(|change| change.timestamp() <= end),
    );

    out.push("BEGIN:VTIMEZONE".to_owned());
    out.push(Line::new("TZID").text(name));
    if changes.is_empty() {
        let info = tz.to_offset_info(from);
        let epoch = DateTime::constant(1970, 1, 1, 0, 0, 0, 0);
        observance(
            out,
            "STANDARD",
            epoch,
            info.offset(),
            info.offset(),
            info.abbreviation(),
            None,
        );
    }
    for (i, change) in changes.iter().enumerate() {
        let at = change.timestamp();
        let before = offset_before(tz, at);
        let dst = change.dst().is_dst();
        let last_of_kind = changes[i + 1..]
            .iter()
            .all(|later| later.dst().is_dst() != dst);
        let rule = last_of_kind.then(|| yearly_rule(tz, at, before)).flatten();
        observance(
            out,
            if dst { "DAYLIGHT" } else { "STANDARD" },
            before.to_datetime(at),
            before,
            change.offset(),
            change.abbreviation(),
            rule,
        );
    }
    out.push("END:VTIMEZONE".to_owned());
}

fn observance(
    out: &mut Vec<String>,
    kind: &str,
    starts: DateTime,
    from: Offset,
    to: Offset,
    abbreviation: &str,
    rule: Option<Rule>,
) {
    out.push(format!("BEGIN:{kind}"));
    out.push(Line::new("DTSTART").value(&ics::local(starts)));
    out.push(Line::new("TZOFFSETFROM").value(&ics::offset(from)));
    out.push(Line::new("TZOFFSETTO").value(&ics::offset(to)));
    if let Some(rule) = rule {
        out.push(Line::new("RRULE").value(&rule.to_string()));
    }
    out.push(Line::new("TZNAME").text(abbreviation));
    out.push(format!("END:{kind}"));
}

fn offset_before(tz: &TimeZone, at: Timestamp) -> Offset {
    tz.to_offset(at.saturating_sub(SECOND).unwrap_or(at))
}

/// The change at `at` as a yearly rule, when the next change of the same kind, about a year
/// later, follows it.
fn yearly_rule(tz: &TimeZone, at: Timestamp, before: Offset) -> Option<Rule> {
    let dst = tz.to_offset_info(at).dst().is_dst();
    let next = tz
        .following(at)
        .find(|change| change.dst().is_dst() == dst)
        .filter(|change| change.timestamp().duration_since(at) <= YEAR + WEEK)?;
    let next_before = offset_before(tz, next.timestamp());
    let rule = Rule::of(before.to_datetime(at));
    (next_before == before
        && next.offset() == tz.to_offset(at)
        && Rule::of(next_before.to_datetime(next.timestamp())) == rule)
        .then_some(rule)
}

/// A yearly change on the nth (or last) weekday of a month at a time of day.
#[derive(Debug, PartialEq, Eq)]
struct Rule {
    month: i8,
    nth: i8,
    weekday: Weekday,
    time: Time,
}

impl Rule {
    fn of(at: DateTime) -> Self {
        let day = at.day();
        let nth = if day + 7 > at.date().days_in_month() {
            -1
        } else {
            (day - 1) / 7 + 1
        };
        Self {
            month: at.month(),
            nth,
            weekday: at.weekday(),
            time: at.time(),
        }
    }
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "FREQ=YEARLY;BYMONTH={};BYDAY={}{}",
            self.month,
            self.nth,
            weekday(self.weekday)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vtimezone(name: &str, from: &str, until: &str) -> String {
        let tz = TimeZone::get(name).unwrap();
        let mut out = Vec::new();
        lines(
            name,
            &tz,
            from.parse().unwrap(),
            until.parse().unwrap(),
            &mut out,
        );
        out.join("\n")
    }

    #[test]
    fn new_york_has_its_changes_and_the_rules_it_keeps() {
        assert_eq!(
            vtimezone(
                "America/New_York",
                "2026-12-11T15:00:00Z",
                "2026-12-11T16:00:00Z"
            ),
            "BEGIN:VTIMEZONE
TZID:America/New_York
BEGIN:STANDARD
DTSTART:20261101T020000
TZOFFSETFROM:-0400
TZOFFSETTO:-0500
TZNAME:EST
END:STANDARD
BEGIN:DAYLIGHT
DTSTART:20270314T020000
TZOFFSETFROM:-0500
TZOFFSETTO:-0400
RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU
TZNAME:EDT
END:DAYLIGHT
BEGIN:STANDARD
DTSTART:20271107T020000
TZOFFSETFROM:-0400
TZOFFSETTO:-0500
RRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU
TZNAME:EST
END:STANDARD
END:VTIMEZONE"
        );
    }

    #[test]
    fn europe_changes_on_the_last_sunday() {
        let london = vtimezone(
            "Europe/London",
            "2026-06-01T09:00:00Z",
            "2026-06-01T10:00:00Z",
        );
        assert!(
            london.contains("RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU"),
            "{london}"
        );
        assert!(
            london.contains("RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU"),
            "{london}"
        );
        assert!(london.contains("TZNAME:BST"), "{london}");
    }

    #[test]
    fn a_zone_without_daylight_saving_has_one_standard_offset() {
        let tokyo = vtimezone("Asia/Tokyo", "2026-12-11T00:00:00Z", "2026-12-11T01:00:00Z");
        assert!(tokyo.contains("TZOFFSETTO:+0900"), "{tokyo}");
        assert!(
            !tokyo.contains("DAYLIGHT") && !tokyo.contains("RRULE"),
            "{tokyo}"
        );

        let fixed = vtimezone("Etc/GMT+5", "2026-12-11T00:00:00Z", "2026-12-11T01:00:00Z");
        assert!(
            fixed.contains("DTSTART:19700101T000000\nTZOFFSETFROM:-0500\nTZOFFSETTO:-0500"),
            "{fixed}"
        );
    }

    #[test]
    fn past_the_horizon_every_change_comes_back_a_year_later() {
        // Changes that drift, such as Morocco's around Ramadan until 2087, would need listing.
        let until = HORIZON.saturating_add(YEAR * 30).unwrap();
        for name in laravel::time::tz::db().available() {
            let tz = TimeZone::get(name.as_str()).unwrap();
            let changes: Vec<_> = tz
                .following(HORIZON)
                .take_while(|change| change.timestamp() < until)
                .collect();
            for pair in changes.windows(3) {
                let gap = pair[2].timestamp().duration_since(pair[0].timestamp());
                assert!(
                    gap >= YEAR - WEEK - SignedDuration::from_hours(24) && gap <= YEAR + WEEK,
                    "{name} changes at {} off a yearly rule: move HORIZON past it",
                    pair[2].timestamp()
                );
            }
        }
    }

    #[test]
    fn a_rule_that_stopped_gets_no_rrule() {
        // Brazil kept daylight saving until 2019.
        let sao_paulo = vtimezone(
            "America/Sao_Paulo",
            "2018-12-01T12:00:00Z",
            "2018-12-01T13:00:00Z",
        );
        assert!(sao_paulo.contains("TZOFFSETTO:-0200"), "{sao_paulo}");
        assert!(!sao_paulo.contains("RRULE"), "{sao_paulo}");
    }
}
