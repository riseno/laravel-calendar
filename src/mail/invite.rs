use std::collections::BTreeMap;

use laravel::mail::{Address, Attachment, Mailable, Message};
use laravel::view::{data, view};

use crate::calendar::{self, Itip};
use crate::models::sequence;
use crate::{Calendar, Component, Error, Event, EventStatus, EventTime};

/// What an invite asks of the calendars it reaches (iTIP's `METHOD`).
///
/// ```
/// use laravel_calendar::Method;
///
/// assert_eq!(Method::Request.as_str(), "REQUEST");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Method {
    /// Add the event, or update it: Yes, No and Maybe.
    Request,
    /// Remove the event.
    Cancel,
}

impl Method {
    /// The `METHOD` value.
    ///
    /// ```
    /// assert_eq!(laravel_calendar::Method::Cancel.as_str(), "CANCEL");
    /// ```
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Request => "REQUEST",
            Self::Cancel => "CANCEL",
        }
    }
}

/// An email invite to an event (iMIP), which Gmail, Outlook and Apple Mail offer to add with Yes,
/// No and Maybe, or an update or a cancellation of one. It's a mailable whose recipients are the
/// event's attendees, so it needs no `mail::to`.
///
/// ```no_run
/// use laravel::mail;
/// use laravel_calendar::{Event, Invite};
///
/// # async fn example(event: Event) -> laravel::Result<()> {
/// mail::queue(Invite::request(&event).await?).await?;
/// // Later, after changing the event: the same uid, a higher SEQUENCE.
/// mail::queue(Invite::request(&event).await?).await?;
/// mail::queue(Invite::cancel(&event).await?).await?;
/// # Ok(()) }
/// ```
///
/// The invite is fixed when it's made: its `SEQUENCE` comes from the database then (one more than
/// the last invite for the uid if the event changed, the same if it didn't), so make it right
/// before sending.
#[derive(Clone, Debug)]
pub struct Invite {
    event: Event,
    method: Method,
    sequence: i32,
    ics: String,
    subject: Option<String>,
}

impl Invite {
    /// An invite to `event`, or an update of one already sent for its uid (`METHOD:REQUEST`).
    ///
    /// ```no_run
    /// use laravel::mail;
    /// use laravel_calendar::{Event, Invite};
    ///
    /// # async fn example(event: Event) -> laravel::Result<()> {
    /// mail::queue(Invite::request(&event).await?).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the event has no uid, no attendees or no start, or when the database can't be
    /// reached. Without an organizer, the invite is from the application's mail sender.
    pub async fn request(event: &Event) -> laravel::Result<Self> {
        Self::one(event, Method::Request).await
    }

    /// The cancellation of `event` (`METHOD:CANCEL`, `STATUS:CANCELLED`), for the invites sent
    /// for its uid. Send it to the attendees who should drop the event: all of them, or one who
    /// was taken off.
    ///
    /// ```no_run
    /// use laravel::mail;
    /// use laravel_calendar::{Event, Invite};
    ///
    /// # async fn example(event: Event) -> laravel::Result<()> {
    /// mail::queue(Invite::cancel(&event).await?).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails as [`request`](Self::request) does.
    pub async fn cancel(event: &Event) -> laravel::Result<Self> {
        Self::one(event, Method::Cancel).await
    }

    async fn one(event: &Event, method: Method) -> laravel::Result<Self> {
        let mut invites = Self::make(vec![(event.clone(), method)]).await?;
        Ok(invites.remove(0))
    }

    /// The invites to `events`, one per uid, with their sequence numbers from one transaction.
    pub(crate) async fn make(events: Vec<(Event, Method)>) -> laravel::Result<Vec<Self>> {
        let mut fingerprints = BTreeMap::new();
        let mut made = Vec::with_capacity(events.len());
        for (mut event, method) in events {
            let Some(uid) = event.uid.clone() else {
                return Err(Error::NoUid { event: event.title }.into());
            };
            if event.attendees.is_empty() {
                return Err(Error::NoAttendees { event: event.title }.into());
            }
            if event.organizer.is_none() {
                event.organizer = Some(laravel::config().mail.from.clone());
            }
            if method == Method::Cancel {
                event = event.status(EventStatus::Cancelled);
            }
            fingerprints.insert(uid.clone(), calendar::fingerprint(&event)?);
            made.push((uid, event, method));
        }
        let sequences = sequence::next(fingerprints).await?;
        made.into_iter()
            .map(|(uid, event, method)| {
                let sequence = sequences[&uid];
                let itip = Itip {
                    method: method.as_str(),
                    stamp: laravel::now().timestamp(),
                    sequence,
                };
                let ics = Calendar::default()
                    .event(event.clone())
                    .render(Some(&itip))?;
                Ok(Self {
                    event,
                    method,
                    sequence,
                    ics,
                    subject: None,
                })
            })
            .collect()
    }

    /// Replaces the subject, which is `Invitation: {title} @ {when}` (`Updated invitation: ..`
    /// for an update, `Cancelled: ..` for a cancellation).
    ///
    /// ```no_run
    /// # async fn example(event: laravel_calendar::Event) -> laravel::Result<()> {
    /// let invite = laravel_calendar::Invite::request(&event).await?.subject("You're on the list");
    /// # Ok(()) }
    /// ```
    #[must_use]
    pub fn subject(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    /// The invite as an attachment for an email of your own, such as the one with the tickets:
    /// `invite.ics`, `text/calendar; charset=utf-8; method=REQUEST`.
    ///
    /// ```no_run
    /// use laravel::mail::Message;
    ///
    /// # async fn example(event: laravel_calendar::Event) -> laravel::Result<()> {
    /// let invite = laravel_calendar::Invite::request(&event).await?;
    /// let message = Message::new().subject("Your tickets").attach(invite.attachment());
    /// # Ok(()) }
    /// ```
    #[must_use]
    pub fn attachment(&self) -> Attachment {
        Attachment::from_bytes(self.ics.clone(), "invite.ics").content_type(format!(
            "text/calendar; charset=utf-8; method={}",
            self.method.as_str()
        ))
    }

    /// Whether it's an invite or update, or a cancellation.
    #[must_use]
    pub const fn method(&self) -> Method {
        self.method
    }

    /// The event's uid.
    #[must_use]
    pub fn uid(&self) -> &str {
        self.event.uid.as_deref().unwrap_or_default()
    }

    /// Its `SEQUENCE`: 0 for the first invite to the event, one more for each change since.
    #[must_use]
    pub const fn sequence(&self) -> i32 {
        self.sequence
    }

    /// The event's title.
    #[must_use]
    pub fn summary(&self) -> &str {
        &self.event.title
    }

    /// The emails it goes to: the event's attendees.
    #[must_use]
    pub fn attendees(&self) -> Vec<&str> {
        self.event
            .attendees
            .iter()
            .map(|attendee| attendee.address.email())
            .collect()
    }

    /// The `.ics` it carries.
    #[must_use]
    pub fn ics(&self) -> &str {
        &self.ics
    }

    /// The `.ics` it carries, read back, to check any property in a test:
    /// `invite.calendar().events()[0].get("LOCATION")`.
    ///
    /// # Panics
    ///
    /// Never: the writer's output always reads back.
    #[must_use]
    pub fn calendar(&self) -> Component {
        crate::parse(&self.ics).expect("the writer's output reads back")
    }

    /// The invite an `.ics` of ours is, as an email of the app's own carries it, for the test
    /// assertions: its method, uid, sequence, title and attendees.
    pub(crate) fn read(ics: &str) -> Option<Self> {
        let calendar = crate::parse(ics).ok()?;
        let method = [Method::Request, Method::Cancel]
            .into_iter()
            .find(|method| calendar.get("METHOD") == Some(method.as_str()))?;
        let entry = *calendar.events().first()?;
        let mut event = Event::create(entry.get("SUMMARY")?).uid(entry.get("UID")?);
        for attendee in entry.all("ATTENDEE") {
            event = event.attendee(attendee.value.strip_prefix("mailto:")?);
        }
        Some(Self {
            event,
            method,
            sequence: entry.get("SEQUENCE")?.parse().ok()?,
            ics: ics.to_owned(),
            subject: None,
        })
    }

    fn default_subject(&self) -> String {
        let when = when(&self.event, Style::Short);
        match (self.method, self.sequence) {
            (Method::Cancel, _) => format!("Cancelled: {} @ {when}", self.event.title),
            (Method::Request, 0) => format!("Invitation: {} @ {when}", self.event.title),
            (Method::Request, _) => format!("Updated invitation: {} @ {when}", self.event.title),
        }
    }
}

impl Mailable for Invite {
    fn build(&self) -> laravel::Result<Message> {
        let to: Vec<Address> = self
            .event
            .attendees
            .iter()
            .map(|attendee| {
                let address = Address::new(attendee.address.email());
                match attendee.address.name() {
                    Some(name) => address.with_name(one_line(name)),
                    None => address,
                }
            })
            .collect();
        let event = &self.event;
        let view = view(
            "calendar::invite",
            data! {
                title => event.title,
                when => when(event, Style::Long),
                location => event.location,
                description => event.description,
                url => event.url,
                organizer => event.organizer.as_ref().map(|organizer| organizer.name().unwrap_or(organizer.email()).to_owned()),
                cancelled => self.method == Method::Cancel,
                updated => self.method == Method::Request && self.sequence > 0,
            },
        );
        Ok(Message::new()
            .to(to)
            .subject(one_line(
                &self
                    .subject
                    .clone()
                    .unwrap_or_else(|| self.default_subject()),
            ))
            .view(view)
            .attach(self.attachment()))
    }
}

/// `text` on one line, as a header needs it: each run of line breaks and other control characters
/// becomes a space, since the mailer refuses a header with them and one title or name from anyone
/// would stop the whole email.
fn one_line(text: &str) -> String {
    text.split(char::is_control)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, Copy)]
enum Style {
    Short,
    Long,
}

/// When the event is, in its own zone: `Fri Dec 11, 2026 15:00 (UTC)` or, long,
/// `Friday, December 11, 2026, 15:00 – 16:00 (UTC)`.
fn when(event: &Event, style: Style) -> String {
    let Some(starts) = &event.starts else {
        return String::new();
    };
    let (day, time) = match style {
        Style::Short => ("%a %b %-d, %Y", "%H:%M"),
        Style::Long => ("%A, %B %-d, %Y", "%H:%M"),
    };
    match (starts, &event.ends) {
        (EventTime::Date(first), Some(EventTime::Date(last))) if last != first => {
            format!("{} – {}", first.strftime(day), last.strftime(day))
        }
        (EventTime::Date(first), _) => first.strftime(day).to_string(),
        (starts, ends) => {
            let (zone, starts) = (starts.zone().unwrap_or("UTC"), starts.local());
            let mut text = format!("{} {}", starts.strftime(day), starts.strftime(time));
            if let (Style::Long, Some(ends)) = (style, ends) {
                let ends = ends
                    .timestamp()
                    .to_zoned_datetime(starts.time_zone().clone());
                if ends.date() == starts.date() {
                    text.push_str(&format!(" – {}", ends.strftime(time)));
                } else {
                    text.push_str(&format!(
                        " – {} {}",
                        ends.strftime(day),
                        ends.strftime(time)
                    ));
                }
            }
            format!("{text} ({zone})")
        }
    }
}
