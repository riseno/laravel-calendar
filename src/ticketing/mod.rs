//! laravel-ticketing's events and tickets in calendars (feature `ticketing`).
//!
//! Each holder has one calendar entry per event: its uid is the event's and the holder's, its
//! description lists the holder's tickets and seats, and its attendee is the holder. So four
//! tickets are one entry, refunding one of them updates it, and refunding the last cancels it.

use std::collections::{BTreeMap, BTreeSet};

use laravel::container::Registrar;
use laravel::db::{self, col};
use laravel::event::Event as Dispatched;
use laravel::mail;
use laravel::time::Timestamp;
use laravel_ticketing::{
    Event as Show, HasTickets, Inbox, Order, OrderCancelled, OrderRefunded, RefundIssued, Ticket,
    TicketStatus, TicketTransferred, TicketType, Venue,
};

use crate::config::uid_domain;
use crate::models::sequence;
use crate::{Event, Invite, Method};

/// How many holders' entries are read and sent at a time.
const CHUNK: usize = 500;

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
        .uid(format!("ticketing-event-{}@{}", show.id, uid_domain()))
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

/// `holder`'s entries for the events not over yet, soonest first, for their private feed, on its
/// own or with events of yours.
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
///         Ok(Calendar::create("My tickets").events(ticketing::upcoming(self).await?))
///     }
/// }
/// ```
///
/// # Errors
///
/// Fails when the database can't be read.
pub async fn upcoming<U: HasTickets>(holder: &U) -> laravel::Result<Vec<Event>> {
    let tickets = holder.tickets().get().await?;
    let ids: BTreeSet<i64> = tickets.iter().map(|ticket| ticket.event_id).collect();
    let now = laravel::now().timestamp();
    let mut entries = Vec::new();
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
            entries.push(entry);
        }
    }
    Ok(entries)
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
    let holders = Ticket::query()
        .filter(Ticket::event_id.eq(show.id) & Ticket::status.eq(TicketStatus::Valid))
        .pluck(Ticket::user_id)
        .await?;
    sync::<U>(show.id, holders.into_iter().flatten(), false).await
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
            let invited = sync::<U>(ticket.event_id, moved.from_user_id, false).await? > 0;
            // The new holder gets an invite when the old one had one.
            sync::<U>(ticket.event_id, [moved.to_user_id], invited).await?;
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
    let mut holders: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    for ticket in tickets {
        if let Some(holder) = ticket.user_id {
            holders.entry(ticket.event_id).or_default().insert(holder);
        }
    }
    for (show, holders) in holders {
        sync::<U>(show, holders, false).await?;
    }
    Ok(())
}

/// Sends each holder's entry for `show` as it is now: an update while they hold tickets, else a
/// cancellation. Only for entries that were invited before, or when `invite` says to start.
/// Returns how many it sent. It reads and sends `CHUNK` holders at a time, so its queries don't
/// grow with the holders.
async fn sync<U: HasTickets>(
    show: i64,
    holders: impl IntoIterator<Item = i64>,
    invite: bool,
) -> laravel::Result<usize> {
    let mut holders: Vec<i64> = holders
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !invite {
        let mut invited = BTreeSet::new();
        for chunk in holders.chunks(CHUNK) {
            let uids = chunk.iter().map(|&holder| uid(show, holder)).collect();
            invited.extend(sequence::invited(uids).await?);
        }
        holders.retain(|&holder| invited.contains(&uid(show, holder)));
    }
    if holders.is_empty() {
        return Ok(0);
    }
    let Some(show) = Show::find(show).await? else {
        return Ok(0);
    };
    let Some(event) = event(&show).await? else {
        return Ok(0);
    };
    let mut sent = 0;
    for chunk in holders.chunks(CHUNK) {
        let users = db::table(U::META.table)
            .filter(col(U::META.key.name()).is_in(chunk))
            .order_by(U::META.key.name())
            .get::<U>()
            .await?;
        let tickets = holder_tickets(show.id, chunk).await?;
        let types = ticket_types(&tickets).await?;
        let mut held: BTreeMap<i64, Vec<Ticket>> = BTreeMap::new();
        for ticket in tickets {
            if let Some(holder) = ticket.user_id {
                held.entry(holder).or_default().push(ticket);
            }
        }
        let mut entries = Vec::new();
        for user in users {
            let holder = user.ticketing_id();
            let holds = held.remove(&holder).unwrap_or_default();
            let entry = describe(
                event.clone(),
                &show,
                holder,
                user.ticketing_email(),
                &holds,
                &types,
            );
            if !entry.attendees.is_empty() {
                let method = if holds.is_empty() {
                    Method::Cancel
                } else {
                    Method::Request
                };
                entries.push((entry, method));
            }
        }
        for invite in Invite::make(entries).await? {
            mail::queue(invite).await?;
            sent += 1;
        }
    }
    Ok(sent)
}

fn uid(show: i64, holder: i64) -> String {
    format!("ticketing-event-{show}-user-{holder}@{}", uid_domain())
}

async fn venue(show: &Show) -> laravel::Result<Option<String>> {
    let Some(id) = show.venue_id else {
        return Ok(None);
    };
    Ok(Venue::find(id).await?.map(|venue| venue.name))
}

/// The valid tickets of `holders` to `show`, in number order.
async fn holder_tickets(show: i64, holders: &[i64]) -> laravel::Result<Vec<Ticket>> {
    Ticket::query()
        .filter(
            Ticket::event_id.eq(show)
                & Ticket::user_id.is_in(holders.iter().map(|&holder| Some(holder)))
                & Ticket::status.eq(TicketStatus::Valid),
        )
        .order_by(Ticket::number)
        .get()
        .await
}

async fn ticket_types(tickets: &[Ticket]) -> laravel::Result<Vec<TicketType>> {
    let ids: BTreeSet<i64> = tickets.iter().map(|ticket| ticket.ticket_type_id).collect();
    TicketType::query()
        .filter(TicketType::id.is_in(ids))
        .get()
        .await
}

/// The holder's entry for `show`, or `None` for an event without a start.
async fn entry(show: &Show, holder: i64, email: Option<String>) -> laravel::Result<Option<Event>> {
    let Some(event) = event(show).await? else {
        return Ok(None);
    };
    let tickets = holder_tickets(show.id, &[holder]).await?;
    let types = ticket_types(&tickets).await?;
    Ok(Some(describe(event, show, holder, email, &tickets, &types)))
}

/// The holder's entry from the `show`'s `event`: its times (or their `tickets`' time slot), the
/// venue, and a line for each valid ticket.
fn describe(
    mut event: Event,
    show: &Show,
    holder: i64,
    email: Option<String>,
    tickets: &[Ticket],
    types: &[TicketType],
) -> Event {
    event = event.uid(uid(show.id, holder));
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
    event
}
