use std::future::Future;
use std::task::{Context, Poll, Waker};

use laravel::mail::{Attachment, MailFake, Message};

use crate::{Invite, Method};

/// Assertions about invites for Laravel's mail fake, which see the invites sent and queued, and
/// those attached to a `Message` of your own, such as the email with the tickets. A failure
/// points at your test.
///
/// ```no_run
/// use laravel::mail;
/// use laravel_calendar::InviteAssertions;
///
/// let mail = mail::fake();
/// // Book the launch...
/// mail.assert_invited("ann@example.com", |invite| invite.summary() == "Launch");
/// mail.assert_not_cancelled("ann@example.com");
/// ```
pub trait InviteAssertions {
    /// An invite or update to `email` matches `predicate`.
    ///
    /// # Panics
    ///
    /// When none does, listing the invites there were.
    fn assert_invited(&self, email: &str, predicate: impl Fn(&Invite) -> bool) -> &Self;

    /// A cancellation to `email` matches `predicate`.
    ///
    /// # Panics
    ///
    /// When none does, listing the invites there were.
    fn assert_cancelled(&self, email: &str, predicate: impl Fn(&Invite) -> bool) -> &Self;

    /// No invite or update went to `email`.
    ///
    /// # Panics
    ///
    /// When one did.
    fn assert_not_invited(&self, email: &str) -> &Self;

    /// No cancellation went to `email`.
    ///
    /// # Panics
    ///
    /// When one did.
    fn assert_not_cancelled(&self, email: &str) -> &Self;
}

impl InviteAssertions for MailFake {
    #[track_caller]
    fn assert_invited(&self, email: &str, predicate: impl Fn(&Invite) -> bool) -> &Self {
        assert_one(self, email, Method::Request, predicate)
    }

    #[track_caller]
    fn assert_cancelled(&self, email: &str, predicate: impl Fn(&Invite) -> bool) -> &Self {
        assert_one(self, email, Method::Cancel, predicate)
    }

    #[track_caller]
    fn assert_not_invited(&self, email: &str) -> &Self {
        assert_none(self, email, Method::Request)
    }

    #[track_caller]
    fn assert_not_cancelled(&self, email: &str) -> &Self {
        assert_none(self, email, Method::Cancel)
    }
}

/// Every invite sent or queued, with whether it went to `email`: the invites, then those that
/// `Message`s carry.
fn invites(mail: &MailFake, email: &str) -> Vec<(bool, Invite)> {
    let sent = mail
        .sent::<Invite>()
        .into_iter()
        .map(|sent| (sent.has_to(email), sent.mailable().clone()));
    let queued = mail
        .queued::<Invite>()
        .into_iter()
        .map(|queued| (queued.has_to(email), queued.mailable().clone()));
    let (sent_messages, queued_messages) = (mail.sent::<Message>(), mail.queued::<Message>());
    let messages = sent_messages
        .iter()
        .map(|sent| &**sent)
        .chain(queued_messages.iter().map(|queued| &**queued));
    let attached = messages.flat_map(|message| {
        message
            .attachments()
            .iter()
            .filter(|attachment| attachment.mime_type().starts_with("text/calendar"))
            .filter_map(|attachment| Invite::read(&text(attachment)?))
            .map(|invite| (message.has_to(email), invite))
    });
    sent.chain(queued).chain(attached).collect()
}

/// The text of an attachment made from bytes, as an invite's is, which is there without waiting;
/// `None` for a file or a URL, which would have to be read.
fn text(attachment: &Attachment) -> Option<String> {
    let read = std::pin::pin!(attachment.bytes());
    match read.poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(Ok(bytes)) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        _ => None,
    }
}

fn listed(invites: &[(bool, Invite)]) -> String {
    if invites.is_empty() {
        return "no invites at all".to_owned();
    }
    let all: Vec<String> = invites
        .iter()
        .map(|(_, invite)| {
            format!(
                "{} `{}` ({}, SEQUENCE {}) to {}",
                invite.method().as_str(),
                invite.summary(),
                invite.uid(),
                invite.sequence(),
                invite.attendees().join(", ")
            )
        })
        .collect();
    all.join("; ")
}

#[track_caller]
fn assert_one<'a>(
    mail: &'a MailFake,
    email: &str,
    method: Method,
    predicate: impl Fn(&Invite) -> bool,
) -> &'a MailFake {
    let invites = invites(mail, email);
    let found = invites
        .iter()
        .any(|(to, invite)| *to && invite.method() == method && predicate(invite));
    assert!(
        found,
        "No {} to {email} matched; there were {}",
        method.as_str(),
        listed(&invites)
    );
    mail
}

#[track_caller]
fn assert_none<'a>(mail: &'a MailFake, email: &str, method: Method) -> &'a MailFake {
    let invites = invites(mail, email);
    let found = invites
        .iter()
        .any(|(to, invite)| *to && invite.method() == method);
    assert!(
        !found,
        "A {} went to {email}; there were {}",
        method.as_str(),
        listed(&invites)
    );
    mail
}
