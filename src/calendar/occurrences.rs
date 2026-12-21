//! When an event starts: its start, and each occurrence of its repeat (RFC 5545 §3.3.10, §3.8.5).

use std::vec;

use laravel::time::civil::{Date, DateTime, Time, Weekday};
use laravel::time::tz::TimeZone;
use laravel::time::{Span, Timestamp};

use super::event::RepeatEnd;
use super::{Event, EventTime, check, like, until_at};

/// The event's starts after `after`, in order, without its exceptions; none for an event that
/// can't be written.
pub(crate) fn after(event: &Event, after: Timestamp) -> impl Iterator<Item = Timestamp> {
    let starts = event.starts.as_ref().filter(|_| check(event).is_ok());
    starts
        .map(|starts| Series::new(event, starts, after))
        .into_iter()
        .flatten()
        .filter(move |at| *at > after)
}

/// Every start of a series but its exceptions, worked out on the wall clock of the zone the event
/// is written in (UTC for an instant, and for a day unless `all_day_in` gave it a zone) and
/// turned into instants with Jiff's `Compatible` rule: a time in a gap takes the offset before
/// it, and a time that happens twice is the first (§3.3.5).
struct Series {
    tz: TimeZone,
    first: DateTime,
    frequency: &'static str,
    interval: u32,
    month: Option<i8>,
    month_day: Option<i8>,
    weekdays: Vec<(i8, Weekday)>,
    except: Vec<Timestamp>,
    until: Option<Timestamp>,
    times: Option<u32>,
    count: u32,
    /// The next period (day, week, month or year from the first) to look in; `None` when there's
    /// none.
    period: Option<i64>,
    /// Periods in a row without a day the rule picks.
    misses: u32,
    days: vec::IntoIter<Date>,
}

impl Series {
    fn new(event: &Event, starts: &EventTime, after: Timestamp) -> Self {
        let (tz, first) = match (starts, &event.day_zone) {
            (EventTime::Date(day), Some(zone)) => (zone.clone(), day.to_datetime(Time::midnight())),
            _ => {
                let local = starts.local();
                (local.time_zone().clone(), local.datetime())
            }
        };
        let mut series = Self {
            tz,
            first,
            frequency: "",
            interval: 1,
            month: None,
            month_day: None,
            weekdays: Vec::new(),
            except: Vec::new(),
            until: None,
            times: None,
            count: 0,
            period: None,
            misses: 0,
            // A one-off starts once.
            days: vec![first.date()].into_iter(),
        };
        series.except = event
            .except
            .iter()
            .filter_map(|at| series.instant(&like(starts, at)))
            .collect();
        let Some(repeat) = &event.repeat else {
            return series;
        };
        let day = first.date();
        series.frequency = repeat.frequency;
        series.interval = repeat.interval;
        series.month = repeat.month;
        series.month_day = repeat.month_day;
        series.weekdays.clone_from(&repeat.days);
        // What the rule doesn't say comes from the start (§3.3.10), as in dateutil.
        if repeat.days.is_empty() && repeat.month_day.is_none() {
            match repeat.frequency {
                "WEEKLY" => series.weekdays.push((0, day.weekday())),
                "MONTHLY" => series.month_day = Some(day.day()),
                "YEARLY" => {
                    series.month = repeat.month.or(Some(day.month()));
                    series.month_day = Some(day.day());
                }
                _ => {}
            }
        }
        match &repeat.end {
            Some(RepeatEnd::Times(n)) => series.times = Some(*n),
            Some(RepeatEnd::Until(until)) => {
                series.until = series.instant(&until_at(starts, until))
            }
            None => {}
        }
        // A count is kept from the start; anything else starts a period before `after`'s, as a
        // time in a gap can land after midnight.
        let period = if series.times.is_some() {
            0
        } else {
            series.period_of(after) - 1
        };
        series.period = Some(period.max(0));
        series.days = Vec::new().into_iter();
        series
    }

    /// `at` on the series' clock: a day starts at the start's time of day, midnight for an all-day
    /// event.
    fn instant(&self, at: &EventTime) -> Option<Timestamp> {
        match at {
            EventTime::Date(day) => self
                .tz
                .to_timestamp(day.to_datetime(self.first.time()))
                .ok(),
            at => Some(at.timestamp()),
        }
    }

    /// The period that `at` falls in.
    fn period_of(&self, at: Timestamp) -> i64 {
        let (from, to) = (
            self.first.date(),
            at.to_zoned_datetime(self.tz.clone()).date(),
        );
        let days = from.duration_until(to).as_secs() / 86_400;
        let periods = match self.frequency {
            "DAILY" => days,
            "WEEKLY" => {
                let monday = |day: Date| i64::from(day.weekday().to_monday_zero_offset());
                (days + monday(from) - monday(to)) / 7
            }
            "MONTHLY" => {
                i64::from(to.year() - from.year()) * 12 + i64::from(to.month() - from.month())
            }
            _ => i64::from(to.year() - from.year()),
        };
        periods / i64::from(self.interval)
    }

    /// The days of the `k`th period that the rule picks, in order: the first period starts on the
    /// start, which always counts (§3.8.5.3). `None` past the last day Jiff knows.
    fn days_in(&self, k: i64) -> Option<Vec<Date>> {
        let n = k.checked_mul(self.interval.into())?;
        let first = self.first.date();
        let (from, to) = match self.frequency {
            "DAILY" => {
                let day = first.checked_add(Span::new().try_days(n).ok()?).ok()?;
                (day, day)
            }
            "WEEKLY" => {
                let back = Span::new().days(first.weekday().to_monday_zero_offset());
                let monday = first.checked_sub(back).ok()?;
                let monday = monday.checked_add(Span::new().try_weeks(n).ok()?).ok()?;
                (monday, monday.checked_add(Span::new().days(6)).ok()?)
            }
            "MONTHLY" => {
                let months = Span::new().try_months(n).ok()?;
                let month = first.first_of_month().checked_add(months).ok()?;
                (month, month.last_of_month())
            }
            _ => {
                let years = Span::new().try_years(n).ok()?;
                let year = first.first_of_year().checked_add(years).ok()?;
                (year, year.last_of_year())
            }
        };
        let mut days: Vec<Date> = from
            .series(Span::new().days(1))
            .take_while(|day| *day <= to)
            .filter(|day| self.picks(*day))
            .collect();
        if k == 0 {
            days.retain(|day| *day > first);
            days.insert(0, first);
        }
        Some(days)
    }

    /// Whether the rule picks the day: `BYMONTH`, `BYMONTHDAY`, `BYDAY`.
    fn picks(&self, day: Date) -> bool {
        let on_month_day = |n: i8| {
            if n > 0 {
                day.day() == n
            } else {
                day.days_in_month() + n + 1 == day.day()
            }
        };
        self.month.is_none_or(|month| day.month() == month)
            && self.month_day.is_none_or(on_month_day)
            && (self.weekdays.is_empty()
                || self.weekdays.iter().any(|&(nth, weekday)| {
                    day.weekday() == weekday && (nth == 0 || self.is_nth(day, nth))
                }))
    }

    /// Whether the day is the `nth` of its weekday in its month, or in its year for a yearly rule
    /// without a month (`-1` the last). Daily and weekly rules, which RFC 5545 gives no numbers,
    /// ignore it, as dateutil does.
    fn is_nth(&self, day: Date, nth: i8) -> bool {
        let (index, length) = match self.frequency {
            "MONTHLY" => (day.day().into(), day.days_in_month().into()),
            "YEARLY" if self.month.is_some() => (day.day().into(), day.days_in_month().into()),
            "YEARLY" => (day.day_of_year(), day.days_in_year()),
            _ => return true,
        };
        let nth = i16::from(nth);
        if nth > 0 {
            (index - 1) / 7 + 1 == nth
        } else {
            (length - index) / 7 + 1 == -nth
        }
    }
}

impl Iterator for Series {
    type Item = Timestamp;

    fn next(&mut self) -> Option<Timestamp> {
        loop {
            if let Some(day) = self.days.next() {
                let at = self.instant(&EventTime::Date(day))?;
                let over = self.until.is_some_and(|until| at > until)
                    || self.times.is_some_and(|times| self.count >= times);
                if over {
                    self.period = None;
                    return None;
                }
                self.count += 1;
                // Left out, but counted (§3.8.5.1).
                if self.except.contains(&at) {
                    continue;
                }
                return Some(at);
            }
            let Some((period, days)) = self
                .period
                .and_then(|period| Some((period, self.days_in(period)?)))
            else {
                self.period = None;
                return None;
            };
            // The days a rule picks repeat with the calendar every 400 years: one that picks none
            // in that many periods never will.
            let cycle = match self.frequency {
                "DAILY" => 146_097,
                "WEEKLY" => 20_871,
                "MONTHLY" => 4_800,
                _ => 400,
            };
            self.misses = if days.is_empty() { self.misses + 1 } else { 0 };
            self.period = (self.misses < cycle).then_some(period + 1);
            self.days = days.into_iter();
        }
    }
}
