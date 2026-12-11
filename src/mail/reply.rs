use crate::{Error, Rsvp};

/// An attendee's answer to an invite: the `METHOD:REPLY` calendar that Gmail, Outlook or Apple
/// Mail sends to the organizer when someone clicks Yes, No or Maybe.
///
/// A reply never adds anyone: look the attendee up among the event's own attendees, and check
/// that the email came from that address, since anyone can send one.
///
/// ```
/// use laravel_calendar::{Reply, Rsvp};
///
/// let reply = Reply::parse(
///     "BEGIN:VCALENDAR\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nUID:launch@acme.test\r\nSEQUENCE:2\r\n\
///      ATTENDEE;PARTSTAT=ACCEPTED:mailto:Ann@Example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
/// )?;
///
/// assert_eq!(reply.uid, "launch@acme.test");
/// assert_eq!(reply.attendee, "ann@example.com");
/// assert_eq!(reply.rsvp, Rsvp::Accepted);
/// assert_eq!(reply.sequence, 2);
/// # Ok::<(), laravel_calendar::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Reply {
    /// The event's uid, as your invite gave it.
    pub uid: String,
    /// The attendee's email, its ASCII letters in lowercase (only those, so that no other letter
    /// folds into one, as the Kelvin sign `K` would into `k`).
    pub attendee: String,
    pub rsvp: Rsvp,
    /// The `SEQUENCE` of the invite they answered; older than your last one means they answered
    /// an earlier version.
    pub sequence: i32,
}

impl Reply {
    /// Reads a reply from the text of a `text/calendar` part or an `.ics` attachment.
    ///
    /// ```
    /// let error = laravel_calendar::Reply::parse("BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nEND:VCALENDAR\r\n").unwrap_err();
    /// assert!(error.to_string().contains("REPLY"));
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the text isn't iCalendar, or isn't a reply with a uid and an attendee's answer.
    pub fn parse(ics: &str) -> Result<Self, Error> {
        let not = |reason: &str| Error::NotAReply {
            reason: reason.to_owned(),
        };
        let calendar = crate::parse(ics)?;
        if !calendar
            .get("METHOD")
            .is_some_and(|method| method.eq_ignore_ascii_case("REPLY"))
        {
            return Err(not("its METHOD isn't REPLY"));
        }
        let event = *calendar
            .events()
            .first()
            .ok_or_else(|| not("it has no event"))?;
        let uid = event
            .get("UID")
            .ok_or_else(|| not("its event has no UID"))?;
        let attendee = event
            .all("ATTENDEE")
            .next()
            .ok_or_else(|| not("it names no attendee"))?;
        let email = attendee
            .value
            .get(..7)
            .filter(|scheme| scheme.eq_ignore_ascii_case("mailto:"))
            .map(|_| attendee.value[7..].trim().to_ascii_lowercase())
            .ok_or_else(|| not("its attendee isn't a mailto: address"))?;
        let rsvp = attendee
            .param("PARTSTAT")
            .and_then(Rsvp::parse)
            .ok_or_else(|| not("its attendee has no answer (PARTSTAT)"))?;
        Ok(Self {
            uid: uid.to_owned(),
            attendee: email,
            rsvp,
            sequence: event
                .get("SEQUENCE")
                .and_then(|n| n.trim().parse().ok())
                .unwrap_or(0),
        })
    }
}
