//! Invites by email (iMIP, RFC 6047): requests, updates and cancellations, the replies that come
//! back, and assertions for tests.

mod assertions;
mod invite;
mod reply;

pub use assertions::InviteAssertions;
pub use invite::{Invite, Method};
pub use reply::Reply;
