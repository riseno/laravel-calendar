use laravel::mail::Address;
use laravel::model::Model;
use laravel::time::civil::{Date, Weekday};
use laravel::time::tz::TimeZone;
use laravel::time::{SignedDuration, Span, Timestamp, ZonedDateTime};

/// When an event starts or ends: an instant written in UTC, a time in a time zone, or a whole
/// day. `starts_at`, `ends_at`, `except` and `until` take any of the three.
///
/// ```
/// use laravel::time::civil::date;
/// use laravel_calendar::EventTime;
///
/// let day: EventTime = date(2026, 12, 24).into();
/// assert!(matches!(day, EventTime::Date(_)));
/// ```
#[derive(Clone, Debug, PartialEq)]
pub enum EventTime {
    /// An instant, written in UTC: `20261211T150000Z`.
    Utc(Timestamp),
    /// A time in a time zone, written with its `TZID`, which gets a `VTIMEZONE`. A zone without
    /// an IANA name, such as a fixed offset, is written in UTC.
    Zoned(ZonedDateTime),
    /// A whole day, for all-day events.
    Date(Date),
}

impl From<Timestamp> for EventTime {
    fn from(at: Timestamp) -> Self {
        Self::Utc(at)
    }
}

impl From<ZonedDateTime> for EventTime {
    fn from(at: ZonedDateTime) -> Self {
        Self::Zoned(at)
    }
}

impl From<&ZonedDateTime> for EventTime {
    fn from(at: &ZonedDateTime) -> Self {
        Self::Zoned(at.clone())
    }
}

impl From<Date> for EventTime {
    fn from(day: Date) -> Self {
        Self::Date(day)
    }
}

impl EventTime {
    /// The IANA zone it's written in: none for an instant, a day, UTC, or a zone without a name
    /// (a fixed offset), which are written in UTC.
    pub(crate) fn zone(&self) -> Option<&str> {
        let Self::Zoned(at) = self else { return None };
        at.time_zone()
            .iana_name()
            .filter(|name| !matches!(*name, "UTC" | "Etc/UTC"))
    }

    /// The time in the zone it's written in, or else in UTC.
    pub(crate) fn local(&self) -> ZonedDateTime {
        match self {
            Self::Zoned(at) if self.zone().is_some() => at.clone(),
            _ => self.timestamp().to_zoned_datetime(TimeZone::UTC),
        }
    }

    /// The instant, with a day at midnight UTC.
    pub(crate) fn timestamp(&self) -> Timestamp {
        match self {
            Self::Utc(at) => *at,
            Self::Zoned(at) => at.timestamp(),
            Self::Date(day) => day
                .to_zoned_datetime(TimeZone::UTC)
                .map_or(Timestamp::UNIX_EPOCH, |at| at.timestamp()),
        }
    }
}

/// An event: a meeting, a booking, a concert. Built from its title, then each part by name.
///
/// ```
/// use laravel::time::{Timestamp, ToSpan};
/// use laravel_calendar::Event;
///
/// let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
/// let launch = Event::create("Launch")
///     .uid("launch-2026@acme.test")
///     .starts_at(starts)
///     .ends_at(starts + 1.hour())
///     .location("Main hall")
///     .attendee("ann@example.com")
///     .alarm_before(15.minutes());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct Event {
    pub(crate) uid: Option<String>,
    pub(crate) title: String,
    pub(crate) starts: Option<EventTime>,
    pub(crate) ends: Option<EventTime>,
    pub(crate) day_zone: Option<TimeZone>,
    pub(crate) location: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) url: Option<String>,
    pub(crate) organizer: Option<Address>,
    pub(crate) attendees: Vec<Attendee>,
    pub(crate) alarms: Vec<SignedDuration>,
    pub(crate) status: Option<EventStatus>,
    pub(crate) categories: Vec<String>,
    pub(crate) repeat: Option<Repeat>,
    pub(crate) except: Vec<EventTime>,
    pub(crate) updated_at: Option<Timestamp>,
}

impl Event {
    /// An event with this title (`SUMMARY`).
    ///
    /// ```
    /// let event = laravel_calendar::Event::create("Launch");
    /// ```
    #[must_use]
    pub fn create(title: impl Into<String>) -> Self {
        Self {
            uid: None,
            title: title.into(),
            starts: None,
            ends: None,
            day_zone: None,
            location: None,
            description: None,
            url: None,
            organizer: None,
            attendees: Vec::new(),
            alarms: Vec::new(),
            status: None,
            categories: Vec::new(),
            repeat: None,
            except: Vec::new(),
            updated_at: None,
        }
    }

    /// The event's identity in everyone's calendar, which must never change: updates and
    /// cancellations find the event by it. For an event that is a row of yours, use
    /// [`uid_for`](Self::uid_for). Invites need one; feeds and links use a hash of the title and
    /// start at your domain when it's missing.
    ///
    /// ```
    /// let event = laravel_calendar::Event::create("Launch").uid("launch-2026@acme.test");
    /// ```
    #[must_use]
    pub fn uid(mut self, uid: impl Into<String>) -> Self {
        self.uid = Some(uid.into());
        self
    }

    /// The uid of the event that `model` is, from its morph name and key at your domain:
    /// `booking-42@acme.test` for the booking 42. The domain is `CALENDAR_UID_DOMAIN`, or else
    /// `APP_URL`'s host; changing it later makes every calendar that has the event keep a copy
    /// that no update or cancellation reaches.
    ///
    /// ```no_run
    /// # use laravel::time::Timestamp;
    /// # #[laravel::model::model] pub struct Booking { pub id: i64, pub title: String, pub starts_at: Timestamp }
    /// # fn example(booking: Booking) {
    /// let event = laravel_calendar::Event::create(&booking.title)
    ///     .uid_for(&booking)
    ///     .starts_at(booking.starts_at);
    /// # }
    /// ```
    #[must_use]
    pub fn uid_for<M: Model>(self, model: &M) -> Self {
        let (morph, key) = (M::META.morph, M::META.key.get(model));
        self.uid(format!("{morph}-{key}@{}", crate::config::uid_domain()))
    }

    /// When the event starts: a `Timestamp` (written in UTC), a `ZonedDateTime` (written in its
    /// time zone) or a `civil::Date`, which makes it an all-day event.
    ///
    /// ```
    /// use laravel::time::civil::date;
    ///
    /// let holiday = laravel_calendar::Event::create("Holiday").starts_at(date(2026, 12, 24));
    /// ```
    #[must_use]
    pub fn starts_at(mut self, at: impl Into<EventTime>) -> Self {
        self.starts = Some(at.into());
        self
    }

    /// When the event ends, of the same kind as its start. For an all-day event, the date is the
    /// event's **last day**: `starts_at(date(2026, 12, 24)).ends_at(date(2026, 12, 26))` is three
    /// days. Without it, a timed event ends when it starts and an all-day event lasts one day.
    ///
    /// ```
    /// use laravel::time::civil::date;
    ///
    /// let holiday = laravel_calendar::Event::create("Holiday")
    ///     .starts_at(date(2026, 12, 24))
    ///     .ends_at(date(2026, 12, 26));
    /// ```
    #[must_use]
    pub fn ends_at(mut self, at: impl Into<EventTime>) -> Self {
        self.ends = Some(at.into());
        self
    }

    /// The zone an all-day event's days are in, such as the family's, for
    /// [`next_after`](Self::next_after) and [`occurrences_after`](Self::occurrences_after): each
    /// day starts at midnight there, as the clocks there go, instead of at midnight UTC. A calendar
    /// file and a link have no zone for a day, so they're unchanged; a timed event's start already
    /// has its zone, and this leaves it alone.
    ///
    /// ```
    /// use laravel::time::civil::date;
    /// use laravel::time::tz::TimeZone;
    /// use laravel::time::Timestamp;
    /// use laravel_calendar::{Event, Repeat};
    ///
    /// let bins = Event::create("Bins out")
    ///     .starts_at(date(2027, 1, 14))
    ///     .all_day_in(TimeZone::get("America/New_York")?)
    ///     .repeat(Repeat::weekly());
    ///
    /// let now: Timestamp = "2027-01-14T03:00:00Z".parse()?;   // Wednesday 22:00 in New York
    /// assert_eq!(bins.next_after(now), Some("2027-01-14T05:00:00Z".parse()?));   // Thursday 00:00 EST
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn all_day_in(mut self, zone: TimeZone) -> Self {
        self.day_zone = Some(zone);
        self
    }

    /// Where it is (`LOCATION`), as people read it.
    ///
    /// ```
    /// let event = laravel_calendar::Event::create("Launch").location("Main hall, 1 Acme Way");
    /// ```
    #[must_use]
    pub fn location(mut self, location: impl Into<String>) -> Self {
        self.location = Some(location.into());
        self
    }

    /// What it's about (`DESCRIPTION`), as plain text; line breaks are kept.
    ///
    /// ```
    /// let event = laravel_calendar::Event::create("Launch").description("Cake at four.\nBring a friend.");
    /// ```
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// A page about the event (`URL`), such as the booking's: an `http://` or `https://` link, as
    /// calendars and the invite email make it clickable. Anything else, such as a `javascript:`
    /// URL, is `Error::BadUrl`, and a feed leaves the URL out of that event.
    ///
    /// ```
    /// let event = laravel_calendar::Event::create("Launch").url("https://acme.test/launch");
    /// ```
    #[must_use]
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// Who organizes it (`ORGANIZER`): an email, an `(email, name)` pair, or anything that becomes
    /// a mail `Address`, such as your `User`. Invites default to the application's mail sender,
    /// and replies (Yes, No, Maybe) go to this address.
    ///
    /// ```
    /// let event = laravel_calendar::Event::create("Launch").organizer(("events@acme.test", "Acme Events"));
    /// ```
    #[must_use]
    pub fn organizer(mut self, organizer: impl Into<Address>) -> Self {
        self.organizer = Some(organizer.into());
        self
    }

    /// Adds someone who is invited (`ATTENDEE`): an email, an `(email, name)` pair, anything that
    /// becomes a mail `Address`, or an [`Attendee`] for an optional guest or a known answer. An
    /// [`Invite`](crate::Invite) goes to the attendees.
    ///
    /// ```
    /// use laravel_calendar::{Attendee, Event};
    ///
    /// let event = Event::create("Launch")
    ///     .attendee("ann@example.com")
    ///     .attendee(("bo@example.com", "Bo"))
    ///     .attendee(Attendee::new("cy@example.com").optional());
    /// ```
    #[must_use]
    pub fn attendee(mut self, attendee: impl Into<Attendee>) -> Self {
        self.attendees.push(attendee.into());
        self
    }

    /// Adds an alarm this long before the event starts (`VALARM`), such as `15.minutes()`.
    /// Outlook and Apple Calendar show it; Google Calendar uses each person's own reminders.
    ///
    /// ```
    /// use laravel::time::ToSpan;
    ///
    /// let event = laravel_calendar::Event::create("Launch").alarm_before(15.minutes());
    /// ```
    #[must_use]
    pub fn alarm_before(mut self, before: impl Into<Span>) -> Self {
        self.alarms.push(to_duration(before.into()));
        self
    }

    /// Whether it's confirmed, tentative or cancelled (`STATUS`). [`Invite::cancel`](crate::Invite::cancel)
    /// sets `Cancelled` itself.
    ///
    /// ```
    /// use laravel_calendar::{Event, EventStatus};
    ///
    /// let event = Event::create("Launch").status(EventStatus::Tentative);
    /// ```
    #[must_use]
    pub fn status(mut self, status: EventStatus) -> Self {
        self.status = Some(status);
        self
    }

    /// Adds a category (`CATEGORIES`), such as `Talk`.
    ///
    /// ```
    /// let event = laravel_calendar::Event::create("Launch").category("Talk").category("Rust");
    /// ```
    #[must_use]
    pub fn category(mut self, category: impl Into<String>) -> Self {
        self.categories.push(category.into());
        self
    }

    /// Makes it repeat (`RRULE`).
    ///
    /// ```
    /// use laravel::time::civil::{Weekday, date};
    /// use laravel_calendar::{Event, Repeat};
    ///
    /// let standup = Event::create("Standup")
    ///     .repeat(Repeat::weekly().on([Weekday::Monday, Weekday::Wednesday]).until(date(2027, 3, 31)));
    /// ```
    #[must_use]
    pub fn repeat(mut self, repeat: Repeat) -> Self {
        self.repeat = Some(repeat);
        self
    }

    /// Leaves out one occurrence of a repeating event (`EXDATE`). A date leaves out that day's
    /// occurrence, at the event's own time of day.
    ///
    /// ```
    /// use laravel::time::civil::date;
    /// use laravel_calendar::{Event, Repeat};
    ///
    /// let standup = Event::create("Standup").repeat(Repeat::daily()).except(date(2026, 12, 25));
    /// ```
    #[must_use]
    pub fn except(mut self, at: impl Into<EventTime>) -> Self {
        self.except.push(at.into());
        self
    }

    /// When the event last changed (`LAST-MODIFIED`), such as its model's `updated_at`. A feed
    /// also stamps the event with it (`DTSTAMP`); without it, the stamp is the event's start, so
    /// the same data gives the same file and its ETag holds.
    ///
    /// ```
    /// use laravel::time::Timestamp;
    ///
    /// let event = laravel_calendar::Event::create("Launch").updated_at(Timestamp::UNIX_EPOCH);
    /// ```
    #[must_use]
    pub fn updated_at(mut self, at: Timestamp) -> Self {
        self.updated_at = Some(at);
        self
    }

    /// Checks that calendars can read the event, as writing it does: a start, an end of the same
    /// kind after it, a repeat on numbers calendars know, and a URL that's a web page. Check an
    /// event built from a form before you save it; returned with `?`, each of these answers 422.
    ///
    /// ```
    /// use laravel::time::{Timestamp, ToSpan};
    /// use laravel_calendar::{Error, Event};
    ///
    /// let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
    /// let backwards = Event::create("Launch").starts_at(starts).ends_at(starts - 1.hour());
    ///
    /// assert_eq!(backwards.validate(), Err(Error::EndsBeforeStart { event: "Launch".into() }));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// The first thing calendars can't read, naming the event and what to change.
    pub fn validate(&self) -> Result<(), crate::Error> {
        crate::calendar::check(self)
    }

    /// When the event next starts after `after` (strictly): its start, or the first occurrence of
    /// its repeat after it, leaving out the [`except`](Self::except) days. `None` once a repeat is
    /// over (its `times` or `until`), for a one-off that has started, and for an event that
    /// [`validate`](Self::validate) refuses. For reminders:
    ///
    /// ```
    /// use laravel::time::{Timestamp, ZonedDateTime};
    /// use laravel_calendar::{Event, Repeat};
    ///
    /// let nine_in_london: ZonedDateTime = "2026-12-07T09:00[Europe/London]".parse()?;
    /// let standup = Event::create("Standup").starts_at(&nine_in_london).repeat(Repeat::weekly());
    ///
    /// let now: Timestamp = "2027-04-01T12:00:00Z".parse()?;
    /// let next: Timestamp = "2027-04-05T08:00:00Z".parse()?;   // Monday 09:00 BST
    /// assert_eq!(standup.next_after(now), Some(next));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// The start is the first occurrence, then the repeat counts as RFC 5545 does: `times` counts
    /// the `except` days too, and dates that don't exist are skipped (`Repeat::monthly()` from the
    /// 31st skips shorter months; from February 29, `Repeat::yearly()` waits for a leap year).
    ///
    /// A zoned event keeps its time on the clock across daylight saving changes: 09:00 in
    /// `Europe/London` is 09:00 GMT in winter and 09:00 BST in summer. A time the clocks skip, such
    /// as 01:30 on the day they go forward, is read with the offset from before the change
    /// (02:30 BST), as RFC 5545 reads it, so that day keeps its occurrence; a time that happens
    /// twice when they go back is the first. A `Timestamp` start repeats in UTC.
    ///
    /// An all-day event's days start at midnight UTC, or at midnight in the zone
    /// [`all_day_in`](Self::all_day_in) gives them.
    #[must_use]
    pub fn next_after(&self, after: Timestamp) -> Option<Timestamp> {
        self.occurrences_after(after).next()
    }

    /// Every start after `after`, in order, as [`next_after`](Self::next_after) finds the first:
    /// endless for a repeat without `times` or `until`, so take what you need. A long-running repeat
    /// starts near `after`, without going through the years before it.
    ///
    /// ```
    /// use laravel::time::Timestamp;
    /// use laravel_calendar::{Event, Repeat};
    ///
    /// let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
    /// let retro = Event::create("Retro").starts_at(starts).repeat(Repeat::weekly().every(2));
    ///
    /// let next_three: Vec<Timestamp> = retro.occurrences_after(starts).take(3).collect();
    /// assert_eq!(next_three[0], "2026-12-25T15:00:00Z".parse()?);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn occurrences_after(&self, after: Timestamp) -> impl Iterator<Item = Timestamp> {
        super::occurrences::after(self, after)
    }

    /// Add-to-calendar links for this event: Google, Outlook.com, Microsoft 365, Yahoo and an
    /// `.ics` file.
    ///
    /// ```
    /// use laravel::time::Timestamp;
    ///
    /// let starts: Timestamp = "2026-12-11T15:00:00Z".parse()?;
    /// let event = laravel_calendar::Event::create("Launch").starts_at(starts);
    /// let google = event.links().google()?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub const fn links(&self) -> crate::Links<'_> {
        crate::Links::new(self)
    }
}

/// Someone invited to an event, for an optional guest or one whose answer you know. A plain
/// email or `(email, name)` pair becomes a required attendee who hasn't answered.
///
/// ```
/// use laravel_calendar::{Attendee, Rsvp};
///
/// let guest = Attendee::new(("cy@example.com", "Cy")).optional();
/// let host = Attendee::new("ann@example.com").answered(Rsvp::Accepted);
/// ```
#[derive(Clone, Debug)]
pub struct Attendee {
    pub(crate) address: Address,
    pub(crate) optional: bool,
    pub(crate) rsvp: Rsvp,
}

impl Attendee {
    /// An attendee: an email, an `(email, name)` pair, or anything that becomes a mail `Address`.
    ///
    /// ```
    /// let attendee = laravel_calendar::Attendee::new("ann@example.com");
    /// ```
    #[must_use]
    pub fn new(address: impl Into<Address>) -> Self {
        Self {
            address: address.into(),
            optional: false,
            rsvp: Rsvp::NeedsAction,
        }
    }

    /// Makes the attendee optional (`ROLE=OPT-PARTICIPANT`).
    ///
    /// ```
    /// let guest = laravel_calendar::Attendee::new("cy@example.com").optional();
    /// ```
    #[must_use]
    pub const fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    /// The attendee's answer (`PARTSTAT`), such as one a [`Reply`](crate::Reply) brought.
    ///
    /// ```
    /// use laravel_calendar::{Attendee, Rsvp};
    ///
    /// let host = Attendee::new("ann@example.com").answered(Rsvp::Accepted);
    /// ```
    #[must_use]
    pub const fn answered(mut self, rsvp: Rsvp) -> Self {
        self.rsvp = rsvp;
        self
    }
}

impl<T: Into<Address>> From<T> for Attendee {
    fn from(address: T) -> Self {
        Self::new(address)
    }
}

/// An attendee's answer to an invite (`PARTSTAT`). It's a model column, a form field and JSON as
/// `needs_action` (the default), `accepted`, `declined` or `tentative`, so a reply's answer can be
/// saved as it is.
///
/// ```no_run
/// use laravel::model::model;
/// use laravel_calendar::Rsvp;
///
/// #[model]
/// pub struct Guest {
///     pub id: i64,
///     pub email: String,
///     pub rsvp: Rsvp,
/// }
/// ```
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    laravel::Enum,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Rsvp {
    /// No answer yet, the default.
    #[default]
    NeedsAction,
    /// Yes.
    Accepted,
    /// No.
    Declined,
    /// Maybe.
    Tentative,
}

impl Rsvp {
    /// The `PARTSTAT` value.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::NeedsAction => "NEEDS-ACTION",
            Self::Accepted => "ACCEPTED",
            Self::Declined => "DECLINED",
            Self::Tentative => "TENTATIVE",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        [
            Self::NeedsAction,
            Self::Accepted,
            Self::Declined,
            Self::Tentative,
        ]
        .into_iter()
        .find(|rsvp| rsvp.as_str().eq_ignore_ascii_case(value))
    }
}

/// Whether an event takes place (`STATUS`).
///
/// ```
/// use laravel_calendar::{Event, EventStatus};
///
/// let event = Event::create("Launch").status(EventStatus::Tentative);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EventStatus {
    Confirmed,
    Tentative,
    Cancelled,
}

impl EventStatus {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "CONFIRMED",
            Self::Tentative => "TENTATIVE",
            Self::Cancelled => "CANCELLED",
        }
    }
}

/// How often a [`Repeat`] repeats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frequency {
    /// `FREQ=DAILY`.
    Daily,
    /// `FREQ=WEEKLY`.
    Weekly,
    /// `FREQ=MONTHLY`.
    Monthly,
    /// `FREQ=YEARLY`.
    Yearly,
}

/// How an event repeats (`RRULE`): every day, week, month or year, on some days, until a date or
/// for a number of times.
///
/// ```
/// use laravel::time::civil::{Weekday, date};
/// use laravel_calendar::Repeat;
///
/// let weekly = Repeat::weekly().on([Weekday::Monday, Weekday::Wednesday]).until(date(2027, 3, 31));
/// let fortnightly = Repeat::weekly().every(2).times(10);
/// let last_friday = Repeat::monthly().on_the(-1, Weekday::Friday);
/// let birthday = Repeat::yearly();
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Repeat {
    pub(crate) frequency: &'static str,
    pub(crate) interval: u32,
    pub(crate) end: Option<RepeatEnd>,
    pub(crate) days: Vec<(i8, Weekday)>,
    pub(crate) month_day: Option<i8>,
    pub(crate) month: Option<i8>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RepeatEnd {
    Times(u32),
    Until(EventTime),
}

impl Repeat {
    const fn with_frequency(frequency: &'static str) -> Self {
        Self {
            frequency,
            interval: 1,
            end: None,
            days: Vec::new(),
            month_day: None,
            month: None,
        }
    }

    /// Every day.
    ///
    /// ```
    /// let daily = laravel_calendar::Repeat::daily();
    /// ```
    #[must_use]
    pub const fn daily() -> Self {
        Self::with_frequency("DAILY")
    }

    /// Every week, on the start's weekday unless [`on`](Self::on) says otherwise.
    ///
    /// ```
    /// let weekly = laravel_calendar::Repeat::weekly();
    /// ```
    #[must_use]
    pub const fn weekly() -> Self {
        Self::with_frequency("WEEKLY")
    }

    /// Every month, on the start's day of the month unless [`on_day`](Self::on_day) or
    /// [`on_the`](Self::on_the) says otherwise.
    ///
    /// ```
    /// let monthly = laravel_calendar::Repeat::monthly();
    /// ```
    #[must_use]
    pub const fn monthly() -> Self {
        Self::with_frequency("MONTHLY")
    }

    /// Every year, on the start's date.
    ///
    /// ```
    /// let yearly = laravel_calendar::Repeat::yearly();
    /// ```
    #[must_use]
    pub const fn yearly() -> Self {
        Self::with_frequency("YEARLY")
    }

    /// Every `n` days, weeks, months or years (`INTERVAL`).
    ///
    /// ```
    /// let fortnightly = laravel_calendar::Repeat::weekly().every(2);
    /// ```
    #[must_use]
    pub const fn every(mut self, n: u32) -> Self {
        self.interval = n;
        self
    }

    /// Stops after `n` occurrences (`COUNT`), replacing an [`until`](Self::until).
    ///
    /// ```
    /// let ten_times = laravel_calendar::Repeat::daily().times(10);
    /// ```
    #[must_use]
    pub fn times(mut self, n: u32) -> Self {
        self.end = Some(RepeatEnd::Times(n));
        self
    }

    /// Stops on this day or at this time (`UNTIL`), replacing a [`times`](Self::times). A date
    /// includes that day's occurrence.
    ///
    /// ```
    /// use laravel::time::civil::date;
    ///
    /// let until_spring = laravel_calendar::Repeat::weekly().until(date(2027, 3, 31));
    /// ```
    #[must_use]
    pub fn until(mut self, at: impl Into<EventTime>) -> Self {
        self.end = Some(RepeatEnd::Until(at.into()));
        self
    }

    /// On these weekdays (`BYDAY`).
    ///
    /// ```
    /// use laravel::time::civil::Weekday;
    ///
    /// let weekdays = laravel_calendar::Repeat::weekly().on([
    ///     Weekday::Monday, Weekday::Tuesday, Weekday::Wednesday, Weekday::Thursday, Weekday::Friday,
    /// ]);
    /// ```
    #[must_use]
    pub fn on(mut self, days: impl IntoIterator<Item = Weekday>) -> Self {
        self.days.extend(days.into_iter().map(|day| (0, day)));
        self
    }

    /// On the `nth` weekday of the month or year (`BYDAY=2MO`); `-1` is the last.
    ///
    /// ```
    /// use laravel::time::civil::Weekday;
    ///
    /// let last_friday = laravel_calendar::Repeat::monthly().on_the(-1, Weekday::Friday);
    /// ```
    #[must_use]
    pub fn on_the(mut self, nth: i8, day: Weekday) -> Self {
        self.days.push((nth, day));
        self
    }

    /// On this day of the month (`BYMONTHDAY`); `-1` is the last.
    ///
    /// ```
    /// let payday = laravel_calendar::Repeat::monthly().on_day(25);
    /// ```
    #[must_use]
    pub const fn on_day(mut self, day: i8) -> Self {
        self.month_day = Some(day);
        self
    }

    /// In this month, 1 to 12 (`BYMONTH`).
    ///
    /// ```
    /// use laravel_calendar::Repeat;
    ///
    /// let thanksgiving = Repeat::yearly().in_month(11).on_the(4, laravel::time::civil::Weekday::Thursday);
    /// ```
    #[must_use]
    pub const fn in_month(mut self, month: i8) -> Self {
        self.month = Some(month);
        self
    }

    /// Days, weeks, months or years: the constructor it was made with.
    ///
    /// ```
    /// use laravel_calendar::{Frequency, Repeat};
    ///
    /// assert_eq!(Repeat::weekly().every(2).frequency(), Frequency::Weekly);
    /// assert_eq!(Repeat::weekly().every(2).interval(), 2);
    /// ```
    #[must_use]
    pub fn frequency(&self) -> Frequency {
        match self.frequency {
            "DAILY" => Frequency::Daily,
            "WEEKLY" => Frequency::Weekly,
            "MONTHLY" => Frequency::Monthly,
            _ => Frequency::Yearly,
        }
    }

    /// The `n` of [`every`](Self::every), 1 unless set.
    #[must_use]
    pub const fn interval(&self) -> u32 {
        self.interval
    }

    /// The `n` of [`times`](Self::times), if the repeat ends by count.
    #[must_use]
    pub const fn count(&self) -> Option<u32> {
        match self.end {
            Some(RepeatEnd::Times(n)) => Some(n),
            _ => None,
        }
    }

    /// What [`until`](Self::until) was given, if the repeat ends by date.
    #[must_use]
    pub fn until_at(&self) -> Option<EventTime> {
        match &self.end {
            Some(RepeatEnd::Until(at)) => Some(at.clone()),
            _ => None,
        }
    }

    /// The weekdays of [`on`](Self::on) and [`on_the`](Self::on_the), in order, as `(nth, day)`;
    /// `nth` is 0 for every such weekday.
    #[must_use]
    pub fn days(&self) -> &[(i8, Weekday)] {
        &self.days
    }

    /// What [`on_day`](Self::on_day) was given.
    #[must_use]
    pub const fn month_day(&self) -> Option<i8> {
        self.month_day
    }

    /// What [`in_month`](Self::in_month) was given.
    #[must_use]
    pub const fn month(&self) -> Option<i8> {
        self.month
    }
}

pub(crate) const fn weekday(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "MO",
        Weekday::Tuesday => "TU",
        Weekday::Wednesday => "WE",
        Weekday::Thursday => "TH",
        Weekday::Friday => "FR",
        Weekday::Saturday => "SA",
        Weekday::Sunday => "SU",
    }
}

/// A span as a duration. Days are 24 hours; a month or a year, which has no fixed length, is
/// counted from 2001-01-01.
pub(crate) fn to_duration(span: Span) -> SignedDuration {
    span.to_duration(laravel::time::civil::date(2001, 1, 1))
        .unwrap_or_default()
}
