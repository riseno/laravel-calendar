//! Add-to-calendar links, in the formats spatie/calendar-links uses. The organizer and the
//! attendees stay out of them, as links go on pages and in emails that others can read.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use crate::{Calendar, Error, Event, EventTime};

/// Everything but RFC 3986's unreserved characters is encoded, so `+` stays a plus and a space is
/// `%20` for every site.
const QUERY: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Add-to-calendar links for an [`Event`], from [`Event::links`].
///
/// ```
/// use laravel::time::Timestamp;
/// use laravel_calendar::Event;
///
/// let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
/// let event = Event::create("Launch").starts_at(starts);
/// let links = event.links();
///
/// assert!(links.google()?.starts_with("https://calendar.google.com/calendar/render?action=TEMPLATE"));
/// assert!(links.ics()?.starts_with("data:text/calendar;charset=utf-8;base64,"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Links<'a> {
    event: &'a Event,
}

/// An event's two ends: times, or days with the day after the last one.
enum Span<'a> {
    Times(&'a EventTime, &'a EventTime),
    Days(Date, Date),
}

impl<'a> Links<'a> {
    pub(crate) const fn new(event: &'a Event) -> Self {
        Self { event }
    }

    fn span(&self) -> Result<Span<'a>, Error> {
        // The checks a file makes, so a link never says what a file would refuse.
        self.event.validate()?;
        let starts = self.event.starts.as_ref().expect("checked by validate");
        let ends = self.event.ends.as_ref().unwrap_or(starts);
        Ok(match (starts, ends) {
            (EventTime::Date(first), EventTime::Date(last)) => {
                Span::Days(*first, last.tomorrow().unwrap_or(*last))
            }
            (starts, ends) => Span::Times(starts, ends),
        })
    }

    /// A link that opens Google Calendar's new-event page with the event filled in, repeats
    /// included.
    ///
    /// ```
    /// use laravel::time::Timestamp;
    ///
    /// let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
    /// let link = laravel_calendar::Event::create("Launch").starts_at(starts).links().google()?;
    /// assert!(link.contains("&dates=20261211T150000Z/20261211T150000Z&text=Launch"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Fails as [`Calendar::to_ics`] does for the event.
    pub fn google(&self) -> Result<String, Error> {
        let mut url = "https://calendar.google.com/calendar/render?action=TEMPLATE".to_owned();
        match self.span()? {
            Span::Days(first, after) => {
                url.push_str(&format!("&dates={}/{}", ymd(first), ymd(after)))
            }
            Span::Times(starts, ends) => match (starts.zone(), ends.zone()) {
                (Some(start_zone), Some(end_zone)) => {
                    url.push_str(&format!("&dates={}/{}", local(starts), local(ends)));
                    if start_zone == end_zone {
                        push(&mut url, "ctz", Some(start_zone));
                    } else {
                        push(&mut url, "stz", Some(start_zone));
                        push(&mut url, "etz", Some(end_zone));
                    }
                }
                _ => url.push_str(&format!(
                    "&dates={}/{}",
                    utc_compact(starts.timestamp()),
                    utc_compact(ends.timestamp())
                )),
            },
        }
        push(&mut url, "text", Some(&self.event.title));
        push(&mut url, "details", self.event.description.as_deref());
        push(&mut url, "location", self.event.location.as_deref());
        let rule = crate::calendar::rrule_line(self.event);
        push(&mut url, "recur", rule.as_deref());
        Ok(url)
    }

    /// A link that opens Outlook.com's new-event page with the event filled in.
    ///
    /// ```
    /// use laravel::time::Timestamp;
    ///
    /// let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
    /// let link = laravel_calendar::Event::create("Launch").starts_at(starts).links().outlook()?;
    /// assert!(link.starts_with("https://outlook.live.com/calendar/action/compose?"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Fails as [`Calendar::to_ics`] does for the event.
    pub fn outlook(&self) -> Result<String, Error> {
        self.microsoft("https://outlook.live.com/calendar/action/compose?path=/calendar/action/compose&rru=addevent")
    }

    /// A link that opens Microsoft 365's (Outlook for work and school) new-event page with the
    /// event filled in.
    ///
    /// ```
    /// use laravel::time::Timestamp;
    ///
    /// let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
    /// let link = laravel_calendar::Event::create("Launch").starts_at(starts).links().office365()?;
    /// assert!(link.starts_with("https://outlook.cloud.microsoft/calendar/deeplink/compose?"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Fails as [`Calendar::to_ics`] does for the event.
    pub fn office365(&self) -> Result<String, Error> {
        self.microsoft(
            "https://outlook.cloud.microsoft/calendar/deeplink/compose?path=/calendar/action/compose&rru=addevent",
        )
    }

    fn microsoft(&self, base: &str) -> Result<String, Error> {
        let mut url = base.to_owned();
        match self.span()? {
            Span::Days(first, after) => url.push_str(&format!(
                "&startdt={}&enddt={}&allday=true",
                first.strftime("%Y-%m-%d"),
                after.strftime("%Y-%m-%d")
            )),
            Span::Times(starts, ends) => url.push_str(&format!(
                "&startdt={}&enddt={}",
                starts.timestamp().strftime("%Y-%m-%dT%H:%M:%SZ"),
                ends.timestamp().strftime("%Y-%m-%dT%H:%M:%SZ")
            )),
        }
        push(&mut url, "subject", Some(&self.event.title));
        push(&mut url, "body", self.event.description.as_deref());
        push(&mut url, "location", self.event.location.as_deref());
        Ok(url)
    }

    /// A link that opens Yahoo Calendar's new-event page with the event filled in. Yahoo has no
    /// time zones: it shows the times as they are in the event's zone, or in UTC.
    ///
    /// ```
    /// use laravel::time::Timestamp;
    ///
    /// let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
    /// let link = laravel_calendar::Event::create("Launch").starts_at(starts).links().yahoo()?;
    /// assert!(link.starts_with("https://calendar.yahoo.com/?v=60&ST=20261211T150000"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Fails as [`Calendar::to_ics`] does for the event.
    pub fn yahoo(&self) -> Result<String, Error> {
        let mut url = "https://calendar.yahoo.com/?v=60".to_owned();
        match self.span()? {
            // Yahoo ignores DUR when ET is there, and has no all-day value for several days.
            Span::Days(first, after) if first.tomorrow().ok() == Some(after) => {
                url.push_str(&format!("&ST={}&DUR=allday", ymd(first)));
            }
            Span::Days(first, after) => {
                url.push_str(&format!("&ST={}&ET={}", ymd(first), ymd(after)))
            }
            Span::Times(starts, ends) => {
                url.push_str(&format!("&ST={}&ET={}", local(starts), local(ends)));
            }
        }
        push(&mut url, "TITLE", Some(&self.event.title));
        push(&mut url, "DESC", self.event.description.as_deref());
        push(&mut url, "in_loc", self.event.location.as_deref());
        Ok(url)
    }

    /// The event as an `.ics` file in a `data:` URL, which a browser downloads and a calendar app
    /// opens, without its organizer and attendees. Gmail and Outlook remove `data:` links from
    /// emails, so email an [`Invite`](crate::Invite) instead.
    ///
    /// ```
    /// use laravel::time::Timestamp;
    ///
    /// let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
    /// let link = laravel_calendar::Event::create("Launch").starts_at(starts).links().ics()?;
    /// assert!(link.starts_with("data:text/calendar;charset=utf-8;base64,QkVHSU46VkNBTEVOREFS"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Fails as [`Calendar::to_ics`] does for the event.
    pub fn ics(&self) -> Result<String, Error> {
        let mut event = self.event.clone();
        event.organizer = None;
        event.attendees.clear();
        let ics = Calendar::default().event(event).to_ics()?;
        Ok(format!(
            "data:text/calendar;charset=utf-8;base64,{}",
            STANDARD.encode(ics)
        ))
    }
}

fn push(url: &mut String, name: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        url.push_str(&format!("&{name}={}", utf8_percent_encode(value, QUERY)));
    }
}

fn ymd(day: Date) -> String {
    day.strftime("%Y%m%d").to_string()
}

fn utc_compact(at: Timestamp) -> String {
    at.strftime("%Y%m%dT%H%M%SZ").to_string()
}

/// A time as its own zone's wall clock, or UTC's.
fn local(at: &EventTime) -> String {
    at.local().strftime("%Y%m%dT%H%M%S").to_string()
}
