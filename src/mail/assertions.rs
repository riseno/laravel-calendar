use laravel::mail::MailFake;

use crate::{Invite, Method};

/// Assertions about invites for Laravel's mail fake, which see the invites sent and queued.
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
    fn assert_invited(&self, email: &str, predicate: impl Fn(&Invite) -> bool) -> &Self {
        assert_one(self, email, Method::Request, predicate)
    }

    fn assert_cancelled(&self, email: &str, predicate: impl Fn(&Invite) -> bool) -> &Self {
        assert_one(self, email, Method::Cancel, predicate)
    }

    fn assert_not_invited(&self, email: &str) -> &Self {
        assert_none(self, email, Method::Request)
    }

    fn assert_not_cancelled(&self, email: &str) -> &Self {
        assert_none(self, email, Method::Cancel)
    }
}

/// Every invite sent or queued, with whether it went to `email`.
fn invites(mail: &MailFake, email: &str) -> Vec<(bool, Invite)> {
    let sent = mail
        .sent::<Invite>()
        .into_iter()
        .map(|sent| (sent.has_to(email), sent.mailable().clone()));
    let queued = mail
        .queued::<Invite>()
        .into_iter()
        .map(|queued| (queued.has_to(email), queued.mailable().clone()));
    sent.chain(queued).collect()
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
