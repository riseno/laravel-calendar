//! laravel-ticketing's events and tickets in calendars (feature `ticketing`).
//!
//! Each holder has one calendar entry per event: its uid is the event's and the holder's, its
//! description lists the holder's tickets and seats, and its attendee is the holder. So four
//! tickets are one entry, refunding one of them updates it, and refunding the last cancels it.

use std::collections::BTreeSet;

use laravel::container::Registrar;
use laravel::db::{self, col};
use laravel::event::Event as Dispatched;
use laravel::mail;
use laravel::time::Timestamp;
use laravel_ticketing::{
    Event as Show, HasTickets, Inbox, Order, OrderCancelled, OrderRefunded, RefundIssued, Ticket,
    TicketStatus, TicketTransferred, TicketType, Venue,
};

use crate::models::sequence;
use crate::{Calendar, Event, Invite};

/// A ticketing event as a calendar event, for a public calendar of what's on: its name, start,
/// end and venue. `None` for an event without a start.
///
/// ```no_run
/// use laravel_calendar::{Calendar, ticketing};
///
/// # async fn example(concert: laravel_ticketing::Event) -> laravel::Result<()> {
/// if let Some(event) = ticketing::event(&concert).await? {
///     let calendar = Calendar::create("What's on").event(event);
/// }
/// # Ok(()) }
/// ```
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn event(show: &Show) -> laravel::Result<Option<Event>> {
    let Some(starts) = show.starts_at else {
        return Ok(None);
    };
    let mut event = Event::create(&show.name)
        .uid(format!("ticketing-event-{}@{}", show.id, host()))
        .starts_at(starts)
        .updated_at(show.updated_at);
    if let Some(ends) = show.ends_at {
        event = event.ends_at(ends);
    }
    if let Some(venue) = venue(show).await? {
        event = event.location(venue);
    }
    Ok(Some(event))
}

/// `holder`'s tickets to `show` as their calendar entry, with their seats, or `None` for an event
/// without a start. A holder without tickets to it gets the entry to cancel.
///
/// ```no_run
/// use laravel_calendar::ticketing;
///
/// # async fn example(user: impl laravel_ticketing::HasTickets, concert: laravel_ticketing::Event) -> laravel::Result<()> {
/// let entry = ticketing::tickets(&user, &concert).await?;
/// # Ok(()) }
/// ```
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn tickets<U: HasTickets>(holder: &U, show: &Show) -> laravel::Result<Option<Event>> {
    entry(show, holder.ticketing_id(), holder.ticketing_email()).await
}

/// The invite to `holder`'s entry for `show`, for the email with their tickets:
/// `message.attach(invite.attachment())`. `None` when the event has no start or the holder no
/// email. Making it records the entry as invited, so changes to the tickets send updates.
///
/// ```no_run
/// use laravel::mail::Message;
/// use laravel_calendar::ticketing;
///
/// # async fn example(user: impl laravel_ticketing::HasTickets, concert: laravel_ticketing::Event) -> laravel::Result<()> {
/// let mut message = Message::new().subject("Your tickets");
/// if let Some(invite) = ticketing::invite(&user, &concert).await? {
///     message = message.attach(invite.attachment());
/// }
/// # Ok(()) }
/// ```
///
/// # Errors
///
/// Fails when the database can't be read or written.
pub async fn invite<U: HasTickets>(holder: &U, show: &Show) -> laravel::Result<Option<Invite>> {
    match tickets(holder, show).await? {
        Some(entry) if !entry.attendees.is_empty() => Ok(Some(Invite::request(&entry).await?)),
        _ => Ok(None),
    }
}

/// `holder`'s upcoming events, an entry each with their tickets, for their private feed.
///
/// ```no_run
/// use laravel::model::model;
/// use laravel_calendar::{Calendar, CalendarFeed, ticketing};
///
/// #[model]
/// pub struct User {
///     pub id: i64,
///     pub email: String,
/// }
///
/// impl laravel_ticketing::HasTickets for User {}
///
/// impl CalendarFeed for User {
///     async fn calendar_feed(&self) -> laravel::Result<Calendar> {
///         ticketing::upcoming(self).await
///     }
/// }
/// ```
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn upcoming<U: HasTickets>(holder: &U) -> laravel::Result<Calendar> {
    let tickets = holder.tickets().get().await?;
    let ids: BTreeSet<i64> = tickets.iter().map(|ticket| ticket.event_id).collect();
    let now = laravel::now().timestamp();
    let mut calendar = Calendar::create("My tickets");
    for show in Show::query()
        .filter(Show::id.is_in(ids))
        .order_by(Show::starts_at)
        .get()
        .await?
    {
        let ends = show.ends_at.or(show.starts_at);
        if ends.is_some_and(|ends| ends >= now)
            && let Some(entry) =
                entry(&show, holder.ticketing_id(), holder.ticketing_email()).await?
        {
            calendar = calendar.event(entry);
        }
    }
    Ok(calendar)
}

/// Sends an update to each holder of tickets to `show` whose entry was invited, after you change
/// the event: its time, its name or its venue. Returns how many were sent.
///
/// ```no_run
/// # async fn example<User: laravel_ticketing::HasTickets>(concert: laravel_ticketing::Event) -> laravel::Result<()> {
/// let sent = laravel_calendar::ticketing::send_updates::<User>(&concert).await?;
/// # Ok(()) }
/// ```
///
/// # Errors
///
/// Fails when the database can't be read or written, or an email can't be queued.
pub async fn send_updates<U: HasTickets>(show: &Show) -> laravel::Result<usize> {
    let tickets = Ticket::query()
        .filter(Ticket::event_id.eq(show.id) & Ticket::status.eq(TicketStatus::Valid))
        .get()
        .await?;
    let holders: BTreeSet<i64> = tickets.iter().filter_map(|ticket| ticket.user_id).collect();
    let mut sent = 0;
    for holder in holders {
        if sync::<U>(show.id, holder, false).await? {
            sent += 1;
        }
    }
    Ok(sent)
}

/// Registers the listeners that update and cancel invited entries as tickets move and orders are
/// refunded or cancelled, for holders of the user model `U`.
pub(crate) fn listen<U: HasTickets>(app: &mut Registrar) {
    app.events()
        .listen(transferred::<U>)
        .listen(refunded_tickets::<U>)
        .listen(refunded::<U>)
        .listen(cancelled::<U>);
}

async fn transferred<U: HasTickets>(moved: Dispatched<TicketTransferred>) -> laravel::Result<()> {
    Inbox::once(
        "laravel-calendar:ticket-transferred",
        &moved.id,
        async || {
            let ticket = Ticket::find_or_fail(moved.ticket_id).await?;
            let invited = match moved.from_user_id {
                Some(from) => sync::<U>(ticket.event_id, from, false).await?,
                None => false,
            };
            // The new holder gets an invite when the old one had one.
            sync::<U>(ticket.event_id, moved.to_user_id, invited).await?;
            Ok(())
        },
    )
    .await?;
    Ok(())
}

async fn refunded_tickets<U: HasTickets>(refund: Dispatched<RefundIssued>) -> laravel::Result<()> {
    Inbox::once("laravel-calendar:refund-issued", &refund.id, async || {
        let tickets = Ticket::query()
            .filter(Ticket::id.is_in(refund.ticket_ids.clone()))
            .get()
            .await?;
        sync_holders::<U>(&tickets).await
    })
    .await?;
    Ok(())
}

async fn refunded<U: HasTickets>(refunded: Dispatched<OrderRefunded>) -> laravel::Result<()> {
    Inbox::once(
        "laravel-calendar:order-refunded",
        &refunded.id,
        async || sync_order::<U>(refunded.order_id).await,
    )
    .await?;
    Ok(())
}

async fn cancelled<U: HasTickets>(cancelled: Dispatched<OrderCancelled>) -> laravel::Result<()> {
    Inbox::once(
        "laravel-calendar:order-cancelled",
        &cancelled.id,
        async || sync_order::<U>(cancelled.order_id).await,
    )
    .await?;
    Ok(())
}

async fn sync_order<U: HasTickets>(order: i64) -> laravel::Result<()> {
    let order = Order::find_or_fail(order).await?;
    let tickets = order.tickets().get().await?;
    sync_holders::<U>(&tickets).await
}

async fn sync_holders<U: HasTickets>(tickets: &[Ticket]) -> laravel::Result<()> {
    let holders: BTreeSet<(i64, i64)> = tickets
        .iter()
        .filter_map(|ticket| Some((ticket.event_id, ticket.user_id?)))
        .collect();
    for (show, holder) in holders {
        sync::<U>(show, holder, false).await?;
    }
    Ok(())
}

/// Sends the holder's entry as it is now: an update while they hold tickets, else a
/// cancellation. Only for an entry that was invited before, or when `invite` says to start.
/// Returns whether it sent one.
async fn sync<U: HasTickets>(show: i64, holder: i64, invite: bool) -> laravel::Result<bool> {
    if !invite && !sequence::exists(&uid(show, holder)).await? {
        return Ok(false);
    }
    let user = db::table(U::META.table)
        .filter(col(U::META.key.name()).eq(holder))
        .first::<U>()
        .await?;
    let Some(user) = user else { return Ok(false) };
    let Some(show) = Show::find(show).await? else {
        return Ok(false);
    };
    let Some(entry) = entry(&show, holder, user.ticketing_email()).await? else {
        return Ok(false);
    };
    if entry.attendees.is_empty() {
        return Ok(false);
    }
    let holds = holder_tickets(show.id, holder).await?;
    let invite = if holds.is_empty() {
        Invite::cancel(&entry).await?
    } else {
        Invite::request(&entry).await?
    };
    mail::queue(invite).await?;
    Ok(true)
}

fn uid(show: i64, holder: i64) -> String {
    format!("ticketing-event-{show}-user-{holder}@{}", host())
}

/// The application's host, so two applications' entries never share a uid in one calendar.
fn host() -> String {
    let url = &laravel::config().app.url;
    let rest = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
    rest.split(['/', ':'])
        .next()
        .unwrap_or("localhost")
        .to_owned()
}

async fn venue(show: &Show) -> laravel::Result<Option<String>> {
    let Some(id) = show.venue_id else {
        return Ok(None);
    };
    Ok(Venue::find(id).await?.map(|venue| venue.name))
}

async fn holder_tickets(show: i64, holder: i64) -> laravel::Result<Vec<Ticket>> {
    Ticket::query()
        .filter(
            Ticket::event_id.eq(show)
                & Ticket::user_id.eq(holder)
                & Ticket::status.eq(TicketStatus::Valid),
        )
        .order_by(Ticket::number)
        .get()
        .await
}

/// The holder's entry for `show`: the event's times (or their tickets' time slot), the venue,
/// and a line for each valid ticket.
async fn entry(show: &Show, holder: i64, email: Option<String>) -> laravel::Result<Option<Event>> {
    let Some(mut event) = event(show).await? else {
        return Ok(None);
    };
    event = event.uid(uid(show.id, holder));
    let tickets = holder_tickets(show.id, holder).await?;
    let types: Vec<TicketType> = TicketType::query()
        .filter(
            TicketType::id.is_in(
                tickets
                    .iter()
                    .map(|ticket| ticket.ticket_type_id)
                    .collect::<Vec<_>>(),
            ),
        )
        .get()
        .await?;
    let type_of = |ticket: &Ticket| types.iter().find(|kind| kind.id == ticket.ticket_type_id);

    // Timed entry (a museum's 10:00 slot): every ticket in the same slot moves the entry to it.
    let slots: BTreeSet<(Timestamp, Option<Timestamp>)> = tickets
        .iter()
        .filter_map(|ticket| {
            type_of(ticket).and_then(|kind| Some((kind.slot_starts_at?, kind.slot_ends_at)))
        })
        .collect();
    if let [(starts, ends)] = slots.into_iter().collect::<Vec<_>>().as_slice() {
        event = event.starts_at(*starts);
        if let Some(ends) = ends {
            event = event.ends_at(*ends);
        }
    }

    let lines: Vec<String> = tickets
        .iter()
        .map(|ticket| {
            let kind = type_of(ticket).map_or("Ticket", |kind| kind.name.as_str());
            match &ticket.seat_label {
                // A seat's label reads "Stalls, row A, seat 12".
                Some(seat) => format!("{kind}: {seat} (ticket {})", ticket.number),
                None => format!("{kind} (ticket {})", ticket.number),
            }
        })
        .collect();
    if !lines.is_empty() {
        let count = match lines.len() {
            1 => "1 ticket".to_owned(),
            n => format!("{n} tickets"),
        };
        event = event.description(format!("{count}:\n{}", lines.join("\n")));
    }
    if let Some(changed) = tickets.iter().map(|ticket| ticket.updated_at).max() {
        event = event.updated_at(changed.max(show.updated_at));
    }
    if let Some(email) = email {
        event = event.attendee(email);
    }
    Ok(Some(event))
}
