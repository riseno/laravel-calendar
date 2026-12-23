//! Feeds over HTTP: a `Calendar` as a response, the route helper, the private feed route and its
//! links.

use std::fmt;

use laravel::db::{self, col};
use laravel::http::middleware::{CacheHeaders, PreventRequestForgery};
use laravel::http::{IntoResponse, Query, Response};
use laravel::routing::{Handler, Route, Router};
use laravel::session::StartSession;
use serde::Serialize;

use crate::calendar::{self, Calendar};
use crate::models::feed::{self, Feeds, OwnerRow};
use crate::{Error, organization};

/// A calendar answers `text/calendar; charset=utf-8`. An event that can't be written (one without
/// a start, say) is left out with a warning in the log that names it, so one bad row doesn't take
/// the feed from everyone who subscribed; one whose URL isn't a web page loses only its URL.
impl IntoResponse for Calendar {
    fn into_response(mut self) -> Response {
        // Debug-quoted: the title is anyone's text, and mustn't start a log line.
        self.events.retain_mut(|event| {
            if let Err(error @ Error::BadUrl { .. }) = calendar::check(event) {
                tracing::warn!("a feed left out an event's URL: {:?}", error.to_string());
                event.url = None;
            }
            match calendar::check(event) {
                Ok(()) => true,
                Err(error) => {
                    tracing::warn!("a feed left out an event: {:?}", error.to_string());
                    false
                }
            }
        });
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
    /// It starts no session and sets no cookie, even in the `web` group, as calendar apps send
    /// none back. Link to it with [`FeedUrl`].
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
            .without_middleware::<StartSession>()
            .without_middleware::<PreventRequestForgery>()
            .middleware(CacheHeaders::new().no_cache().etag())
    }
}

/// The private feed's token. It rides in the query string, which Laravel keeps out of its logs and
/// traces, as it does the signature; they record the path.
#[laravel::query]
pub(crate) struct FeedToken {
    token: String,
}

/// `GET /calendar/feeds/feed.ics?token=..`: a private feed, behind its signature. A token that was
/// revoked, or whose owner or organization is gone, is a 404. The owner is read inside the
/// organization its link was made in. `CalendarFeed::calendar_feed_url` links to it.
pub(crate) async fn feed(
    Query(FeedToken { token }): Query<FeedToken>,
) -> laravel::Result<Response> {
    let owner = organization::central(|| {
        db::table(feed::TABLE)
            .select(["owner_type", "owner_id", "organization_id"])
            .filter(col("token_hash").eq(feed::hash(&token)))
            .first::<OwnerRow>()
    })
    .await?
    .ok_or_else(|| laravel::abort(404))?;
    let feeds = laravel::resolve::<Feeds>().await?;
    let feed = feeds
        .0
        .get(owner.owner_type.as_str())
        .ok_or_else(|| laravel::abort(404))?;
    let calendar = organization::within(owner.organization_id, || (feed.load)(owner.owner_id))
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
#[derive(Clone, PartialEq, Eq, Serialize)]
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

/// Without the query, which holds a private feed's token and signature, so that a value logged
/// with `{:?}` doesn't hand out the feed: `FeedUrl("https://acme.test/calendar/feeds/feed.ics?…")`.
impl fmt::Debug for FeedUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = match self.https.split_once('?') {
            Some((url, _)) => format!("{url}?…"),
            None => self.https.clone(),
        };
        f.debug_tuple("FeedUrl").field(&shown).finish()
    }
}

impl fmt::Display for FeedUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.https)
    }
}
