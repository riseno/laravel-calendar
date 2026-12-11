//! Feeds over HTTP: a `Calendar` as a response, the route helper, the private feed route and its
//! links.

use std::fmt;

use laravel::db::{self, col};
use laravel::http::middleware::CacheHeaders;
use laravel::http::{IntoResponse, Response};
use laravel::routing::{Handler, Params, Route, Router};
use serde::Serialize;

use crate::Calendar;
use crate::models::feed::{self, Feeds, OwnerRow};

/// A calendar answers `text/calendar; charset=utf-8`. A calendar that can't be written (an event
/// without a start) answers the error, a 500 that names the event.
impl IntoResponse for Calendar {
    fn into_response(self) -> Response {
        match self.to_ics() {
            Ok(ics) => ics
                .into_response()
                .with_header("content-type", "text/calendar; charset=utf-8"),
            Err(error) => laravel::Error::from(error).into_response(),
        }
    }
}

/// `route.calendar(..)`: a feed route.
///
/// ```no_run
/// use laravel::prelude::*;
/// use laravel_calendar::{Calendar, CalendarRoutes};
///
/// pub async fn team() -> laravel::Result<Calendar> {
///     // Read the team's events from the database here...
///     Ok(Calendar::create("Team"))
/// }
///
/// pub fn routes(route: &mut Router) {
///     route.calendar("/calendars/team.ics", team);
/// }
/// ```
pub trait CalendarRoutes {
    /// Serves the calendar the handler returns at `uri`, for `GET` and `HEAD`: `text/calendar`,
    /// an ETag of its contents, and `304 Not Modified` for a calendar app that already has them.
    /// Link to it with [`FeedUrl`].
    fn calendar<H, T>(&mut self, uri: &str, handler: H) -> &mut Route
    where
        H: Handler<T>,
        T: 'static;
}

impl CalendarRoutes for Router {
    fn calendar<H, T>(&mut self, uri: &str, handler: H) -> &mut Route
    where
        H: Handler<T>,
        T: 'static,
    {
        self.get(uri, handler)
            .middleware(CacheHeaders::new().no_cache().etag())
    }
}

/// `GET /calendar/feeds/{token}.ics`: a private feed, behind its signature. A token that was
/// revoked, or whose owner is gone, is a 404. `CalendarFeed::calendar_feed_url` links to it.
pub(crate) async fn feed(Params(token): Params<String>) -> laravel::Result<Response> {
    let token = token.strip_suffix(".ics").unwrap_or(&token);
    let owner = db::table(feed::TABLE)
        .select(["owner_type", "owner_id"])
        .filter(col("token_hash").eq(feed::hash(token)))
        .first::<OwnerRow>()
        .await?
        .ok_or_else(|| laravel::abort(404))?;
    let feeds = laravel::resolve::<Feeds>().await?;
    let load = feeds
        .0
        .get(owner.owner_type.as_str())
        .ok_or_else(|| laravel::abort(404))?;
    let calendar = load(owner.owner_id)
        .await?
        .ok_or_else(|| laravel::abort(404))?;
    Ok(calendar.into_response())
}

/// A feed's link, as `https://` for Google Calendar's "From URL" and as `webcal://`, which opens
/// Apple Calendar and Outlook's subscribe dialog. It shows as the `https://` link, and serializes
/// as both: `{"https": "..", "webcal": ".."}`.
///
/// ```
/// use laravel_calendar::FeedUrl;
///
/// let url = FeedUrl::new("https://acme.test/calendars/team.ics");
/// assert_eq!(url.webcal(), "webcal://acme.test/calendars/team.ics");
/// assert_eq!(url.to_string(), "https://acme.test/calendars/team.ics");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FeedUrl {
    https: String,
    webcal: String,
}

impl FeedUrl {
    /// The links to a feed at this URL, such as `route!(calendars::team)?` for a public one.
    ///
    /// ```
    /// let url = laravel_calendar::FeedUrl::new("http://localhost/calendars/team.ics");
    /// assert_eq!(url.webcal(), "webcal://localhost/calendars/team.ics");
    /// ```
    #[must_use]
    pub fn new(url: impl Into<String>) -> Self {
        let https = url.into();
        let rest = https
            .strip_prefix("https://")
            .or_else(|| https.strip_prefix("http://"))
            .unwrap_or(&https);
        let webcal = format!("webcal://{rest}");
        Self { https, webcal }
    }

    /// The `https://` link (or `http://`, as the application's URL is).
    ///
    /// ```
    /// let url = laravel_calendar::FeedUrl::new("https://acme.test/team.ics");
    /// assert_eq!(url.https(), "https://acme.test/team.ics");
    /// ```
    #[must_use]
    pub fn https(&self) -> &str {
        &self.https
    }

    /// The `webcal://` link.
    ///
    /// ```
    /// let url = laravel_calendar::FeedUrl::new("https://acme.test/team.ics");
    /// assert_eq!(url.webcal(), "webcal://acme.test/team.ics");
    /// ```
    #[must_use]
    pub fn webcal(&self) -> &str {
        &self.webcal
    }
}

impl fmt::Display for FeedUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.https)
    }
}
