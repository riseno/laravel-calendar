//! laravel-ticketing's events and tickets: one entry per holder per event, in the ticket email,
//! in the buyer's feed, and updated or cancelled as tickets move and orders are refunded.

#![cfg(feature = "ticketing")]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{User, cluster};
use laravel::db;
use laravel::mail::{self, Message};
use laravel::time::{Timestamp, ToSpan};
use laravel_calendar::{Calendar, InviteAssertions, ticketing};
use laravel_ticketing::{Event as Show, Money, Order, Outbox, Payment, Ticket, TicketType, Venue};

async fn user(name: &str) -> User {
    User::create()
        .name(name)
        .email(format!("{}@example.com", name.to_lowercase()))
        .await
        .unwrap()
}

/// Rust Fest at the Main Hall, from `starts` for three hours, with general admission.
async fn concert(starts: Timestamp) -> (Show, TicketType) {
    let venue = Venue::create().name("Main Hall").await.unwrap();
    let concert = Show::create()
        .name("Rust Fest")
        .starts_at(starts)
        .ends_at(starts + 3.hours())
        .venue_id(venue.id)
        .await
        .unwrap();
    let ga = concert
        .ticket_types()
        .create()
        .name("General admission")
        .capacity(100)
        .price(Money::of("49.00", "USD").unwrap())
        .await
        .unwrap();
    (concert, ga)
}

/// `n` tickets sold at the box office to `user`.
async fn sell(ga: &TicketType, user: &User, n: i64) -> Vec<Ticket> {
    let hold = ga.hold(n).for_user(user).await.unwrap();
    hold.pay(Payment::offline("cash"))
        .await
        .unwrap()
        .issue()
        .await
        .unwrap()
}

fn tomorrow() -> Timestamp {
    "2026-12-12T19:00:00Z".parse().unwrap()
}

#[laravel::test]
async fn a_ticketing_event_and_a_holders_tickets_become_calendar_events() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let (concert, ga) = concert(tomorrow()).await;
            let event = ticketing::event(&concert).await.unwrap().unwrap();
            let calendar = laravel_calendar::parse(
                &laravel_calendar::Calendar::create("What's on")
                    .event(event)
                    .to_ics()
                    .unwrap(),
            )
            .unwrap();
            let entry = calendar.events()[0];
            assert_eq!(entry.get("SUMMARY"), Some("Rust Fest"));
            assert_eq!(entry.get("LOCATION"), Some("Main Hall"));
            assert_eq!(entry.get("DTSTART"), Some("20261212T190000Z"));
            assert_eq!(entry.get("DTEND"), Some("20261212T220000Z"));
            assert_eq!(
                entry.get("UID"),
                Some(format!("ticketing-event-{}@localhost", concert.id).as_str())
            );

            let ann = user("Ann").await;
            sell(&ga, &ann, 2).await;
            let mine = ticketing::tickets(&ann, &concert).await.unwrap().unwrap();
            let ics = laravel_calendar::Calendar::default()
                .event(mine)
                .to_ics()
                .unwrap();
            let entry = laravel_calendar::parse(&ics).unwrap();
            let entry = entry.events()[0];
            assert_eq!(
                entry.get("DESCRIPTION"),
                Some("2 tickets:\nGeneral admission (ticket 1)\nGeneral admission (ticket 2)")
            );
            assert_eq!(
                entry.all("ATTENDEE").next().unwrap().value,
                "mailto:ann@example.com"
            );
            assert_eq!(
                entry.get("UID"),
                Some(format!("ticketing-event-{}-user-{}@localhost", concert.id, ann.id).as_str())
            );

            // A seated ticket says where to sit.
            let venue = Venue::find_or_fail(concert.venue_id.unwrap())
                .await
                .unwrap();
            let stalls = venue.sections().create().name("Stalls").await.unwrap();
            stalls.add_row("A", 1..=4).await.unwrap();
            let reserved = concert
                .ticket_types()
                .create()
                .name("Reserved")
                .capacity(0)
                .price(Money::of("79.00", "USD").unwrap())
                .await
                .unwrap();
            reserved.add_seats(&stalls).await.unwrap();
            let reserved = TicketType::find_or_fail(reserved.id).await.unwrap();
            let bo = user("Bo").await;
            sell(&reserved, &bo, 1).await;
            let seated = ticketing::tickets(&bo, &concert).await.unwrap().unwrap();
            let ics = laravel_calendar::Calendar::default()
                .event(seated)
                .to_ics()
                .unwrap();
            let description = laravel_calendar::parse(&ics).unwrap().events()[0]
                .get("DESCRIPTION")
                .unwrap()
                .to_owned();
            assert!(
                description.starts_with("1 ticket:\nReserved: Stalls, row A, seat "),
                "{description}"
            );

            let unscheduled = Show::create().name("TBA").await.unwrap();
            assert!(
                ticketing::event(&unscheduled).await.unwrap().is_none(),
                "no start, no calendar event"
            );
        })
        .await;
}

#[laravel::test]
async fn the_ticket_email_carries_the_invite_and_changes_send_updates_and_cancellations() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let fake = mail::fake();
            let (mut concert, ga) = concert(tomorrow()).await;
            let (ann, bo, cy) = (user("Ann").await, user("Bo").await, user("Cy").await);
            let tickets = sell(&ga, &ann, 2).await;
            Outbox::publish().await.unwrap();

            // The app's own ticket email, with the invite attached.
            let invite = ticketing::invite(&ann, &concert).await.unwrap().unwrap();
            assert_eq!(invite.sequence(), 0);
            let email = Message::new()
                .to("ann@example.com")
                .subject("Your tickets")
                .attach(invite.attachment());
            let rendered = mail::render(email).unwrap();
            assert_eq!(
                rendered.attachments()[0].mime_type(),
                "text/calendar; charset=utf-8; method=REQUEST"
            );

            // A ticket moves to Bo: Ann's entry is updated, and Bo gets one of his own.
            tickets[0].transfer_to(&bo).await.unwrap();
            Outbox::publish().await.unwrap();
            fake.assert_invited("ann@example.com", |invite| {
                invite.sequence() == 1
                    && invite.calendar().events()[0].get("DESCRIPTION")
                        == Some("1 ticket:\nGeneral admission (ticket 2)")
            });
            fake.assert_invited("bo@example.com", |invite| {
                invite.sequence() == 0
                    && invite.calendar().events()[0].get("DESCRIPTION")
                        == Some("1 ticket:\nGeneral admission (ticket 1)")
            });

            // Ann's last ticket is refunded: her entry is cancelled.
            let ticket = Ticket::find_or_fail(tickets[1].id).await.unwrap();
            ticket.refund().await.unwrap();
            Outbox::publish().await.unwrap();
            fake.assert_cancelled("ann@example.com", |invite| invite.sequence() == 2);
            fake.assert_not_cancelled("bo@example.com");

            // The event moves: Bo, invited, hears; Cy, never invited, doesn't.
            sell(&ga, &cy, 1).await;
            Outbox::publish().await.unwrap();
            concert
                .update()
                .starts_at(tomorrow() + 1.hour())
                .ends_at(tomorrow() + 4.hours())
                .await
                .unwrap();
            assert_eq!(ticketing::send_updates::<User>(&concert).await.unwrap(), 1);
            fake.assert_invited("bo@example.com", |invite| {
                invite.sequence() == 1
                    && invite.calendar().events()[0].get("DTSTART") == Some("20261212T200000Z")
            });
            fake.assert_not_invited("cy@example.com");

            // Cy's order is cancelled: nothing to cancel, as Cy never had an invite.
            let order = laravel_ticketing::Order::query()
                .filter(laravel_ticketing::Order::user_id.eq(cy.id))
                .first_or_fail()
                .await
                .unwrap();
            order.cancel().await.unwrap();
            Outbox::publish().await.unwrap();
            fake.assert_not_cancelled("cy@example.com");
        })
        .await;
}

#[laravel::test]
async fn an_update_to_every_holder_takes_as_many_queries_for_five_holders_as_for_two() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let fake = mail::fake();
            let queries = Arc::new(AtomicUsize::new(0));
            let counter = Arc::clone(&queries);
            db::listen(move |_| {
                counter.fetch_add(1, Ordering::Relaxed);
            });
            let (mut concert, ga) = concert(tomorrow()).await;
            let mut holders = 0;
            let mut counts = Vec::new();
            for (hours, total) in [(1, 2), (2, 5)] {
                while holders < total {
                    holders += 1;
                    let holder = user(&format!("Holder{holders}")).await;
                    sell(&ga, &holder, 2).await;
                    ticketing::invite(&holder, &concert).await.unwrap();
                }
                concert
                    .update()
                    .starts_at(tomorrow() + hours.hours())
                    .await
                    .unwrap();
                let before = queries.load(Ordering::Relaxed);
                assert_eq!(
                    ticketing::send_updates::<User>(&concert).await.unwrap(),
                    total
                );
                counts.push(queries.load(Ordering::Relaxed) - before);
            }
            // The holders, which were invited, the event, its venue, the users, their tickets and
            // the types; then the transaction with the sequences: begin, upsert, select, update
            // and commit.
            assert_eq!(counts, [12, 12], "queries for 2 and 5 holders");
            fake.assert_invited("holder5@example.com", |invite| {
                let entry = invite.calendar();
                let entry = entry.events()[0];
                invite.attendees() == ["holder5@example.com"]
                    && invite.sequence() == 1
                    && entry.get("DTSTART") == Some("20261212T210000Z")
                    && entry
                        .get("DESCRIPTION")
                        .is_some_and(|text| text.starts_with("2 tickets:"))
            });
        })
        .await;
}

#[laravel::test]
async fn a_buyers_feed_has_their_upcoming_events_beside_the_apps_own() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let ann = user("Ann").await;
            let (past, old) = concert("2026-11-01T19:00:00Z".parse().unwrap()).await;
            let (next, ga) = concert(tomorrow()).await;
            sell(&old, &ann, 1).await;
            sell(&ga, &ann, 3).await;
            let ics = Calendar::create("Ann's calendar")
                .event(
                    laravel_calendar::Event::create("Design review")
                        .uid("meeting-1@acme.test")
                        .starts_at(tomorrow()),
                )
                .events(ticketing::upcoming(&ann).await.unwrap())
                .to_ics()
                .unwrap();
            let calendar = laravel_calendar::parse(&ics).unwrap();
            assert_eq!(calendar.get("X-WR-CALNAME"), Some("Ann's calendar"));
            let uids: Vec<_> = calendar
                .events()
                .iter()
                .map(|event| event.get("UID").unwrap().to_owned())
                .collect();
            assert_eq!(
                uids,
                [
                    "meeting-1@acme.test".to_owned(),
                    format!("ticketing-event-{}-user-{}@localhost", next.id, ann.id)
                ],
                "not {}",
                past.id
            );
            assert!(
                calendar.events()[1]
                    .get("DESCRIPTION")
                    .unwrap()
                    .starts_with("3 tickets:")
            );
        })
        .await;
}

#[laravel::test]
async fn a_holder_sees_only_their_own_tickets_and_a_cancelled_order_reaches_each_holder() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let fake = mail::fake();
            let (concert, ga) = concert(tomorrow()).await;
            let (ann, bo, cy) = (user("Ann").await, user("Bo").await, user("Cy").await);
            let anns = sell(&ga, &ann, 2).await;
            sell(&ga, &bo, 3).await;
            Outbox::publish().await.unwrap();

            // Each holder's invite and feed name them alone, with their own tickets.
            for (holder, other, count) in [
                (&ann, "bo@example.com", "2 tickets:"),
                (&bo, "ann@example.com", "3 tickets:"),
            ] {
                let invite = ticketing::invite(holder, &concert).await.unwrap().unwrap();
                assert_eq!(invite.attendees(), [holder.email.as_str()]);
                let feed = Calendar::default()
                    .events(ticketing::upcoming(holder).await.unwrap())
                    .to_ics()
                    .unwrap();
                for ics in [invite.ics(), feed.as_str()] {
                    assert!(!ics.contains(other), "{ics}");
                    let calendar = laravel_calendar::parse(ics).unwrap();
                    let description = calendar.events()[0].get("DESCRIPTION").unwrap();
                    assert!(description.starts_with(count), "{description}");
                }
            }

            // Ann gives Cy a ticket, then her order is cancelled: Cy's entry goes with hers, and
            // Bo's stays.
            anns[0].transfer_to(&cy).await.unwrap();
            Outbox::publish().await.unwrap();
            fake.assert_invited("cy@example.com", |invite| {
                invite.attendees() == ["cy@example.com"]
            });
            let order = Order::find_or_fail(anns[0].order_id).await.unwrap();
            order.cancel().await.unwrap();
            Outbox::publish().await.unwrap();
            fake.assert_cancelled("ann@example.com", |_| true)
                .assert_cancelled("cy@example.com", |_| true)
                .assert_not_cancelled("bo@example.com");
        })
        .await;
}

#[laravel::test]
async fn every_server_names_an_entry_at_the_uid_domain_so_another_can_cancel_it() {
    let cluster = cluster(1).await;
    let servers = [0, 1].map(|_| {
        cluster.instance(|builder| builder.with_env("CALENDAR_UID_DOMAIN", "tickets.acme.test"))
    });
    let (order, uid) = servers[0]
        .scope(async || {
            let (concert, ga) = concert(tomorrow()).await;
            let ann = user("Ann").await;
            let tickets = sell(&ga, &ann, 1).await;
            let invite = ticketing::invite(&ann, &concert).await.unwrap().unwrap();
            let public = ticketing::event(&concert).await.unwrap().unwrap();
            let public =
                laravel_calendar::parse(&Calendar::default().event(public).to_ics().unwrap())
                    .unwrap();
            assert_eq!(
                public.events()[0].get("UID"),
                Some(format!("ticketing-event-{}@tickets.acme.test", concert.id).as_str())
            );
            (tickets[0].order_id, invite.uid().to_owned())
        })
        .await;
    assert!(uid.ends_with("-user-1@tickets.acme.test"), "{uid}");

    servers[1]
        .scope(async || {
            let fake = mail::fake();
            Outbox::publish().await.unwrap();
            Order::find_or_fail(order)
                .await
                .unwrap()
                .cancel()
                .await
                .unwrap();
            Outbox::publish().await.unwrap();
            fake.assert_cancelled("ann@example.com", |invite| {
                invite.uid() == uid && invite.sequence() == 1
            });
        })
        .await;
}
