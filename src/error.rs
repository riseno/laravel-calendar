use laravel::errors::Status;

/// Why a calendar, an invite or a feed couldn't be made. Each message names the event or the
/// model, and what to do next.
///
/// Returned from a handler with `?`, an event whose own data no calendar can read (it ends before
/// it starts, mixes a date and a time, or has a repeat or URL calendars refuse) answers `422`, as
/// does text that isn't iCalendar; the rest answer `500`.
///
/// ```
/// use laravel_calendar::{Calendar, Error, Event};
///
/// let error = Calendar::create("Team").event(Event::create("Launch")).to_ics().unwrap_err();
///
/// assert_eq!(error, Error::NoStart { event: "Launch".into() });
/// assert!(error.to_string().contains(".starts_at(..)"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Status)]
#[non_exhaustive]
pub enum Error {
    /// The event has no start.
    #[error("The event `{event}` has no start: give it one with .starts_at(..).")]
    NoStart { event: String },

    /// The event ends before it starts.
    #[error(
        "The event `{event}` ends before it starts: give .ends_at(..) a time after .starts_at(..)."
    )]
    #[status(422)]
    EndsBeforeStart { event: String },

    /// The event starts on a date and ends at a time, or the other way round.
    #[error(
        "The event `{event}` starts and ends with different kinds of time: give .starts_at(..) and .ends_at(..) two dates for an all-day event, or two times."
    )]
    #[status(422)]
    MixedTimes { event: String },

    /// The event repeats on a number that no calendar can read, such as `.on_day(40)`.
    #[error(
        "The event `{event}` repeats with .{part}({value}), which no calendar can read: give it {range}."
    )]
    #[status(422)]
    BadRepeat {
        event: String,
        part: &'static str,
        value: i64,
        range: &'static str,
    },

    /// The event's URL isn't a web page, such as a `javascript:` URL.
    #[error(
        "The event `{event}` has a URL that isn't a web page: give .url(..) an http:// or https:// link."
    )]
    #[status(422)]
    BadUrl { event: String, url: String },

    /// An invite's event has no UID, which updates and cancellations need.
    #[error(
        "The event `{event}` has no uid, which an invite needs so that its updates and cancellation find it: give it one that never changes, such as .uid(\"booking-42@acme.test\")."
    )]
    NoUid { event: String },

    /// An invite's event has nobody to go to.
    #[error(
        "The event `{event}` has no attendees, so its invite would go to nobody: add them with .attendee(..)."
    )]
    NoAttendees { event: String },

    /// A model's feed was asked for, but the model isn't registered as a feed.
    #[error(
        "`{model}` isn't a calendar feed of this application: register it with CalendarServiceProvider::new().feed::<{model}>()."
    )]
    FeedNotRegistered { model: String },

    /// The text isn't iCalendar.
    #[error("That isn't iCalendar text: {reason}.")]
    #[status(422)]
    Parse { reason: String },

    /// The text is iCalendar, but its event holds something an `Event` can't, such as a repeat
    /// every hour or a time zone that is neither IANA's nor Windows'.
    #[error("That event can't be read: {reason}.")]
    #[status(422)]
    Unsupported { reason: String },

    /// The calendar is iCalendar, but not a reply to an invite.
    #[error("That calendar isn't a reply to an invite: {reason}.")]
    #[status(422)]
    NotAReply { reason: String },
}
