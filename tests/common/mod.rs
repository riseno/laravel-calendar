//! Several application instances in one process, sharing one database and one `APP_KEY` the way
//! separate servers do: each `Application` has its own pool, container and clock. Every test
//! gets a database of its own, migrated for real.
//!
//! The database is SQLite in a file, or the server `TEST_DATABASE_URL` names, as CI's PostgreSQL
//! and MySQL jobs do: each test creates its own database there and drops it afterwards.

#![allow(dead_code, reason = "each test file uses some of these")]

use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine as _;
use laravel::db;
use laravel::foundation::ApplicationBuilder;
use laravel::model::{BelongsTo, model};
use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_calendar::{
    Calendar, CalendarFeed, CalendarRoutes, CalendarServiceProvider, Event, Rsvp,
};

laravel::db::migrations!(fn migrations = "tests/migrations");

/// When the tests run.
pub const NOW: &str = "2026-12-11T12:00:00Z";

/// The key every instance shares, as servers share theirs.
pub fn app_key(seed: u8) -> String {
    format!(
        "base64:{}",
        base64::engine::general_purpose::STANDARD.encode([seed; 32])
    )
}

#[model]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
pub struct Booking {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub starts_at: Timestamp,
    pub ends_at: Timestamp,
    pub url: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

impl Booking {
    pub fn event(&self) -> Event {
        let event = Event::create(&self.title)
            .uid(format!("booking-{}@acme.test", self.id))
            .starts_at(self.starts_at)
            .ends_at(self.ends_at)
            .updated_at(self.updated_at);
        match &self.url {
            Some(url) => event.url(url),
            None => event,
        }
    }
}

/// Someone invited to a booking, with their answer as a column.
#[model]
pub struct Guest {
    pub id: i64,
    pub email: String,
    #[default]
    pub rsvp: Rsvp,
}

impl CalendarFeed for User {
    async fn calendar_feed(&self) -> laravel::Result<Calendar> {
        let bookings = Booking::query()
            .filter(Booking::user_id.eq(self.id))
            .order_by(Booking::id)
            .get()
            .await?;
        Ok(Calendar::create(format!("{}'s bookings", self.name))
            .events(bookings.iter().map(Booking::event)))
    }
}

#[cfg(feature = "ticketing")]
impl laravel_ticketing::HasTickets for User {}

/// A model keyed by a string its users choose, such as a handle.
#[model]
pub struct Team {
    #[key]
    pub handle: String,
    pub name: String,
}

impl CalendarFeed for Team {
    async fn calendar_feed(&self) -> laravel::Result<Calendar> {
        Ok(Calendar::create(&self.name))
    }
}

/// A model that has a feed but isn't registered as one.
#[model(table = "users")]
pub struct Unregistered {
    pub id: i64,
}

impl CalendarFeed for Unregistered {
    async fn calendar_feed(&self) -> laravel::Result<Calendar> {
        Ok(Calendar::default())
    }
}

/// A family's homes and outings, each a laravel-organization organization's rows, as Housebell's
/// households are. Their tables are `tests/organization-migrations`'.
#[cfg(feature = "organization")]
pub mod families {
    use laravel::model::model;
    use laravel::time::Timestamp;
    use laravel_calendar::{Calendar, CalendarFeed, Event};
    use laravel_organization::{BelongsToTenant, belongs_to_organization};

    #[belongs_to_organization]
    #[model]
    pub struct Household {
        pub id: i64,
        pub organization_id: i64,
        pub name: String,
    }

    #[belongs_to_organization]
    #[model]
    pub struct Outing {
        pub id: i64,
        pub organization_id: i64,
        pub household_id: i64,
        pub title: String,
        pub starts_at: Timestamp,
    }

    impl CalendarFeed for Household {
        async fn calendar_feed(&self) -> laravel::Result<Calendar> {
            let outings = Outing::scoped()
                .filter(Outing::household_id.eq(self.id))
                .order_by(Outing::id)
                .get()
                .await?;
            Ok(
                Calendar::create(&self.name).events(outings.iter().map(|outing| {
                    Event::create(&outing.title)
                        .uid_for(outing)
                        .starts_at(outing.starts_at)
                })),
            )
        }
    }
}

/// `GET /calendars/team.ics`: every booking, a public feed.
pub async fn team() -> laravel::Result<Calendar> {
    let bookings = Booking::query().order_by(Booking::id).get().await?;
    Ok(Calendar::create("Team").events(bookings.iter().map(Booking::event)))
}

/// Several instances of one application on one database.
pub struct Cluster {
    pub apps: Vec<Application>,
    /// The database's URL.
    pub url: String,
    database: Database,
}

enum Database {
    File(String),
    /// The server's URL and the database's name.
    Server(String, String),
}

impl Cluster {
    pub fn app(&self) -> &Application {
        &self.apps[0]
    }

    /// Runs `work` on instance `i`, as a request to that server would.
    pub async fn on<T>(&self, i: usize, work: impl AsyncFnOnce() -> T) -> T {
        self.apps[i % self.apps.len()].scope(work).await
    }

    /// Another instance on the same database, configured further.
    pub fn instance(
        &self,
        configure: impl FnOnce(ApplicationBuilder) -> ApplicationBuilder,
    ) -> Application {
        at_now(configure(configure_on(&self.url)).create())
    }
}

impl Drop for Cluster {
    fn drop(&mut self) {
        match &self.database {
            Database::File(file) => {
                for suffix in ["", "-wal", "-shm"] {
                    let _ = std::fs::remove_file(format!("{file}{suffix}"));
                }
            }
            // On a runtime of its own, as `Drop` can't await, connected to the server's own
            // database, as a database can't be dropped from inside it.
            Database::Server(server, name) => {
                let (server, name) = (server.clone(), name.clone());
                let dropped = std::thread::spawn(move || {
                    let (maintenance, sql) = if server.starts_with("postgres") {
                        (
                            "postgres",
                            format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"),
                        )
                    } else {
                        ("mysql", format!("DROP DATABASE IF EXISTS `{name}`"))
                    };
                    let app = Application::configure()
                        .for_testing(env!("CARGO_MANIFEST_DIR"))
                        .with_env("DATABASE_URL", format!("{server}/{maintenance}"))
                        .create();
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .expect("a runtime to drop the database");
                    runtime.block_on(app.scope(async || {
                        db::default_connection()?
                            .query(db::AssertSqlSafe(sql))
                            .statement()
                            .await
                    }))
                });
                if let Ok(Err(error)) = dropped.join() {
                    eprintln!("couldn't drop the test database: {error}");
                }
            }
        }
    }
}

static DATABASES: AtomicU64 = AtomicU64::new(0);

/// A new database's URL: a file for SQLite, or a database on `TEST_DATABASE_URL`'s server.
fn new_database() -> (String, Database) {
    let name = format!(
        "calendar_{}_{}",
        std::process::id(),
        DATABASES.fetch_add(1, Ordering::Relaxed)
    );
    match std::env::var("TEST_DATABASE_URL") {
        Ok(url) => {
            let (server, _) = url
                .rsplit_once('/')
                .expect("TEST_DATABASE_URL names a database");
            (
                format!("{server}/{name}"),
                Database::Server(server.to_owned(), name),
            )
        }
        Err(_) => {
            let file = std::env::temp_dir().join(format!("{name}.sqlite"));
            let file = file.to_string_lossy().into_owned();
            (
                format!("sqlite://{file}?mode=rwc&journal_mode=wal&busy_timeout=20000"),
                Database::File(file),
            )
        }
    }
}

/// One instance's configuration, on `url`.
pub fn configure_on(url: &str) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DATABASE_URL", url),
            ("DB_MAX_CONNECTIONS", "4"),
            ("APP_KEY", app_key(1).as_str()),
            ("MAIL_FROM_ADDRESS", "events@acme.test"),
            ("MAIL_FROM_NAME", "Acme Events"),
        ])
        .with_migrations(migrations())
        .with_providers(|providers| {
            #[cfg(feature = "ticketing")]
            providers.add(laravel_ticketing::TicketingServiceProvider::new());
            let calendar = CalendarServiceProvider::new().feed::<User>().feed::<Team>();
            #[cfg(feature = "organization")]
            let calendar = calendar.scoped_feed::<families::Household>();
            #[cfg(feature = "ticketing")]
            let calendar = calendar.ticketing::<User>();
            providers.add(calendar);
        })
        // In the web group, as the README's src/routes/web.rs has it.
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.calendar("/calendars/team.ics", team);
            });
        })
}

/// The instance with its clock stopped at [`NOW`].
fn at_now(app: Application) -> Application {
    app.travel_to(NOW.parse::<Timestamp>().expect("a timestamp"));
    app
}

/// `n` instances on a new, migrated database.
pub async fn cluster(n: usize) -> Cluster {
    cluster_with(n, configure_on).await
}

/// `n` instances on a new database, as `configure` sets one up on its URL, migrated with its
/// migrations.
pub async fn cluster_with(n: usize, configure: impl Fn(&str) -> ApplicationBuilder) -> Cluster {
    let (url, database) = new_database();
    let apps: Vec<Application> = (0..n).map(|_| at_now(configure(&url).create())).collect();
    apps[0]
        .command("migrate:fresh --force")
        .await
        .assert_successful();
    Cluster {
        apps,
        url,
        database,
    }
}

/// A user and their bookings, made on the current instance.
pub async fn user_with_bookings(name: &str, email: &str, titles: &[&str]) -> laravel::Result<User> {
    let user = User::create().name(name).email(email).await?;
    let starts: Timestamp = "2026-12-14T10:00:00Z".parse()?;
    for (day, title) in titles.iter().enumerate() {
        let starts = starts + laravel::time::SignedDuration::from_hours(24 * day as i64);
        Booking::create()
            .user_id(user.id)
            .title(*title)
            .starts_at(starts)
            .ends_at(starts + laravel::time::SignedDuration::from_hours(1))
            .await?;
    }
    Ok(user)
}

/// Compares with `tests/golden/{name}.ics`; `GOLDEN=update` writes it instead.
pub fn golden(name: &str, ics: &str) {
    let path = format!("{}/tests/golden/{name}.ics", env!("CARGO_MANIFEST_DIR"));
    if std::env::var("GOLDEN").as_deref() == Ok("update") {
        std::fs::write(&path, ics).expect("the golden file is written");
    }
    let expected =
        std::fs::read_to_string(&path).expect("the golden file exists: run with GOLDEN=update");
    assert_eq!(
        ics, expected,
        "{name}.ics changed; if that's right, run with GOLDEN=update"
    );
}

/// The path and query of an absolute URL, which the test client requests.
pub fn path_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.find('/')
        .map_or_else(|| "/".to_owned(), |slash| rest[slash..].to_owned())
}
