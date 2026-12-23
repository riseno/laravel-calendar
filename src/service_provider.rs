use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel::http::middleware::{CacheHeaders, ValidateSignature};

use crate::CalendarFeed;
use crate::config::{self, Settings};
use crate::models::feed::{self, Feeds};

laravel::db::migrations!(pub(crate) fn migrations = "database/migrations");

/// Registers the package: its two tables (`calendar_feed_tokens`, `calendar_sequences`), the
/// invite email's view (`calendar::invite`), and the private feed route
/// (`/calendar/feeds/feed.ics?token=..`) for the models you name with [`feed`](Self::feed). In
/// production, the application doesn't start until `APP_URL` is its public URL.
///
/// ```no_run
/// use laravel::Application;
/// use laravel_calendar::CalendarServiceProvider;
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64 }
/// # impl laravel_calendar::CalendarFeed for User {
/// #     async fn calendar_feed(&self) -> laravel::Result<laravel_calendar::Calendar> { unimplemented!() }
/// # }
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(CalendarServiceProvider::new().feed::<User>());
/// });
/// # let _ = app;
/// ```
#[derive(Clone, Default)]
pub struct CalendarServiceProvider {
    feeds: Feeds,
    #[cfg(feature = "ticketing")]
    ticketing: Option<fn(&mut Registrar)>,
}

impl CalendarServiceProvider {
    /// The provider, with no private feeds yet.
    ///
    /// ```
    /// let provider = laravel_calendar::CalendarServiceProvider::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Serves a private feed for each row of `M`, as [`CalendarFeed`] builds it.
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # #[model] pub struct User { pub id: i64 }
    /// # impl laravel_calendar::CalendarFeed for User {
    /// #     async fn calendar_feed(&self) -> laravel::Result<laravel_calendar::Calendar> { unimplemented!() }
    /// # }
    /// let provider = laravel_calendar::CalendarServiceProvider::new().feed::<User>();
    /// ```
    ///
    /// With the `organization` feature, a link made inside an organization has its feed read
    /// inside it; register a model scoped to one with [`scoped_feed`](Self::scoped_feed) instead.
    #[must_use]
    pub fn feed<M: CalendarFeed>(mut self) -> Self {
        self.feeds.0.insert(M::META.morph, feed::feed::<M>());
        self
    }

    /// Serves a private feed for each row of `M`, a model scoped to a laravel-organization
    /// organization (`#[belongs_to_organization]`), such as a family's home. A row's link is made
    /// inside its organization, and its feed reads the row with `M::scoped()` inside that
    /// organization, so the guard and row-level security hold for it and another organization's
    /// row isn't found. Feature `organization`.
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # use laravel_organization::belongs_to_organization;
    /// # #[belongs_to_organization]
    /// # #[model] pub struct Household { pub id: i64, pub organization_id: i64 }
    /// # impl laravel_calendar::CalendarFeed for Household {
    /// #     async fn calendar_feed(&self) -> laravel::Result<laravel_calendar::Calendar> { unimplemented!() }
    /// # }
    /// let provider = laravel_calendar::CalendarServiceProvider::new().scoped_feed::<Household>();
    /// ```
    #[cfg(feature = "organization")]
    #[must_use]
    pub fn scoped_feed<M: CalendarFeed + laravel_organization::BelongsToTenant>(mut self) -> Self {
        self.feeds.0.insert(M::META.morph, feed::scoped_feed::<M>());
        self
    }

    /// Updates and cancels the invited calendar entries of laravel-ticketing's holders, users of
    /// the model `U`, as their tickets move to someone else and their orders are refunded or
    /// cancelled. Feature `ticketing`.
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # #[model] pub struct User { pub id: i64, pub email: String }
    /// # impl laravel_ticketing::HasTickets for User {}
    /// let provider = laravel_calendar::CalendarServiceProvider::new().ticketing::<User>();
    /// ```
    #[cfg(feature = "ticketing")]
    #[must_use]
    pub fn ticketing<U: laravel_ticketing::HasTickets>(mut self) -> Self {
        self.ticketing = Some(crate::ticketing::listen::<U>);
        self
    }
}

impl ServiceProvider for CalendarServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(Settings::from_env(env));
    }

    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
        app.views()
            .namespace("calendar", laravel::embed!("resources/views"));
        let feeds = self.feeds.clone();
        app.singleton(move |_| {
            let feeds = feeds.clone();
            async move { Ok(feeds) }
        });
        #[cfg(feature = "ticketing")]
        if let Some(listen) = self.ticketing {
            listen(app);
        }
        #[cfg(feature = "organization")]
        app.events().listen(crate::organization::purged);
        // Outside the web group: calendar apps keep no session and send no CSRF token.
        app.routing().routes(|route| {
            route
                .get("/calendar/feeds/feed.ics", crate::http::feed)
                .middleware(ValidateSignature)
                .middleware(CacheHeaders::new().private().no_cache().etag());
        });
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        config::check_app_url(app.config())
    }
}
