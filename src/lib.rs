#![doc = include_str!("../README.md")]

mod calendar;
mod config;
mod error;
mod http;
mod links;
mod mail;
mod models;
mod organization;
mod service_provider;
#[cfg(feature = "ticketing")]
pub mod ticketing;

pub use calendar::{
    Attendee, Calendar, Component, Event, EventStatus, EventTime, Frequency, Property, Repeat,
    Rsvp, parse,
};
pub use error::Error;
pub use http::{CalendarRoutes, FeedUrl};
pub use links::Links;
pub use mail::{Invite, InviteAssertions, Method, Reply};
pub use models::CalendarFeed;
pub use service_provider::CalendarServiceProvider;
