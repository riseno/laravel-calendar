//! Feeds: served from the database on each request, cacheable with an ETag, and private ones
//! behind a signed, revocable link whose token is stored hashed.

mod common;

use common::{Booking, Team, Unregistered, cluster, path_of, user_with_bookings};
use laravel::Application;
use laravel::db::{self, col};
use laravel::testing::prelude::*;
use laravel_calendar::{CalendarFeed, Error, FeedUrl};

/// The token in a private feed's link.
fn token_of(url: &FeedUrl) -> String {
    let (_, query) = url.https().split_once("?token=").expect("a token");
    query.split('&').next().unwrap().to_owned()
}

#[laravel::test]
async fn a_public_feed_is_a_calendar_with_an_etag_and_a_304_when_nothing_changed() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            user_with_bookings("Ann", "ann@example.com", &["Launch"])
                .await
                .unwrap()
        })
        .await;

    let response = cluster.app().get("/calendars/team.ics").await;
    response
        .assert_ok()
        .assert_header("content-type", "text/calendar; charset=utf-8")
        .assert_header("cache-control", "no-cache");
    let etag = response.header("etag").expect("an ETag").to_owned();
    let calendar = laravel_calendar::parse(&response.text()).unwrap();
    assert_eq!(calendar.get("X-WR-CALNAME"), Some("Team"));
    assert_eq!(calendar.events()[0].get("SUMMARY"), Some("Launch"));

    cluster
        .app()
        .get("/calendars/team.ics")
        .header("if-none-match", &etag)
        .await
        .assert_status(304);

    // A change in the database is in the next response, with another ETag.
    cluster
        .on(0, async || {
            user_with_bookings("Bo", "bo@example.com", &["Retro"])
                .await
                .unwrap()
        })
        .await;
    let changed = cluster
        .app()
        .get("/calendars/team.ics")
        .header("if-none-match", &etag)
        .await;
    changed.assert_ok();
    assert_ne!(changed.header("etag"), Some(etag.as_str()));
    assert_eq!(
        laravel_calendar::parse(&changed.text())
            .unwrap()
            .events()
            .len(),
        2
    );
}

#[laravel::test]
async fn polling_a_feed_in_the_web_group_keeps_no_session() {
    let cluster = cluster(1).await;
    let response = cluster.app().get("/calendars/team.ics").await;
    response.assert_ok();
    assert_eq!(
        response.header("set-cookie"),
        None,
        "a calendar app sends no cookie back"
    );
    let etag = response.header("etag").unwrap().to_owned();
    let unchanged = cluster
        .app()
        .get("/calendars/team.ics")
        .header("if-none-match", &etag)
        .await;
    unchanged.assert_status(304);
    assert_eq!(unchanged.header("set-cookie"), None);
}

#[laravel::test]
async fn a_feed_leaves_out_an_event_it_cant_write_and_serves_the_rest() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            user_with_bookings("Ann", "ann@example.com", &["Launch"])
                .await
                .unwrap();
            let starts: laravel::time::Timestamp = "2026-12-15T10:00:00Z".parse().unwrap();
            Booking::create()
                .user_id(1)
                .title("Backwards\nERROR forged line")
                .starts_at(starts)
                .ends_at(starts - laravel::time::SignedDuration::from_hours(1))
                .await
                .unwrap();
        })
        .await;

    let (response, logged) = logged(cluster.app().get("/calendars/team.ics")).await;
    response.assert_ok();
    let calendar = laravel_calendar::parse(&response.text()).unwrap();
    let titles: Vec<_> = calendar
        .events()
        .iter()
        .map(|event| event.get("SUMMARY").unwrap().to_owned())
        .collect();
    assert_eq!(titles, ["Launch"]);
    assert!(
        logged.contains("WARN") && logged.contains("Backwards\\nERROR forged line"),
        "a warning names it, on one line: {logged}"
    );
}

#[laravel::test]
async fn a_feed_keeps_an_event_whose_url_isnt_a_web_page_without_its_url() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let ann = user_with_bookings("Ann", "ann@example.com", &[])
                .await
                .unwrap();
            let starts: laravel::time::Timestamp = "2026-12-15T10:00:00Z".parse().unwrap();
            Booking::create()
                .user_id(ann.id)
                .title("Launch")
                .starts_at(starts)
                .ends_at(starts)
                .url("javascript:alert(1)")
                .await
                .unwrap();
        })
        .await;

    let (response, logged) = logged(cluster.app().get("/calendars/team.ics")).await;
    let calendar = laravel_calendar::parse(&response.assert_ok().text()).unwrap();
    let [launch] = calendar.events()[..] else {
        panic!("one event")
    };
    assert_eq!(launch.get("URL"), None);
    assert!(
        logged.contains("WARN")
            && logged.contains("left out an event's URL")
            && logged.contains("`Launch`"),
        "{logged}"
    );
}

#[laravel::test]
async fn a_private_feed_shows_its_owners_events_as_the_database_has_them() {
    let cluster = cluster(1).await;
    let (ann, url) = cluster
        .on(0, async || {
            let ann = user_with_bookings("Ann", "ann@example.com", &["Launch", "Retro"])
                .await
                .unwrap();
            user_with_bookings("Bo", "bo@example.com", &["Bo's dentist"])
                .await
                .unwrap();
            let url = ann.calendar_feed_url().await.unwrap();
            (ann, url)
        })
        .await;
    assert!(
        url.https().starts_with("http://localhost/calendar/feeds/"),
        "{url}"
    );
    assert!(url.https().contains("/feed.ics?token="), "{url}");
    assert!(url.https().contains("&signature="), "{url}");
    assert!(
        url.webcal()
            .starts_with("webcal://localhost/calendar/feeds/"),
        "{url}"
    );

    let response = cluster.app().get(path_of(url.https())).await;
    response
        .assert_ok()
        .assert_header("content-type", "text/calendar; charset=utf-8")
        .assert_header("cache-control", "private, no-cache");
    let calendar = laravel_calendar::parse(&response.text()).unwrap();
    assert_eq!(calendar.get("X-WR-CALNAME"), Some("Ann's bookings"));
    let titles: Vec<_> = calendar
        .events()
        .iter()
        .map(|event| event.get("SUMMARY").unwrap().to_owned())
        .collect();
    assert_eq!(titles, ["Launch", "Retro"], "only Ann's");

    cluster
        .on(0, async || {
            let booking = Booking::query()
                .filter(Booking::title.eq("Retro"))
                .first_or_fail()
                .await
                .unwrap();
            booking.delete().await.unwrap();
        })
        .await;
    let calendar =
        laravel_calendar::parse(&cluster.app().get(path_of(url.https())).await.text()).unwrap();
    assert_eq!(calendar.events().len(), 1, "read again from the database");

    // The link is the same on every call and on every server, until it's revoked.
    let other = cluster.instance(|builder| builder);
    let again = other
        .scope(async || ann.calendar_feed_url().await.unwrap())
        .await;
    assert_eq!(again, url);
}

#[laravel::test]
async fn the_token_is_stored_hashed_and_encrypted_never_as_it_is() {
    let cluster = cluster(1).await;
    let (url, rows) = cluster
        .on(0, async || {
            let ann = user_with_bookings("Ann", "ann@example.com", &[])
                .await
                .unwrap();
            let url = ann.calendar_feed_url().await.unwrap();
            #[derive(db::FromRow)]
            struct Row {
                owner_type: String,
                owner_id: String,
                token_hash: String,
                token: String,
            }
            let rows: Vec<Row> = db::table("calendar_feed_tokens").get().await.unwrap();
            (
                url,
                rows.into_iter()
                    .map(|r| (r.owner_type, r.owner_id, r.token_hash, r.token))
                    .collect::<Vec<_>>(),
            )
        })
        .await;
    let token = token_of(&url);
    assert_eq!(token.len(), 40);
    let [(owner_type, owner_id, token_hash, stored)] = rows.as_slice() else {
        panic!("one row: {rows:?}")
    };
    assert_eq!((owner_type.as_str(), owner_id.as_str()), ("user", "1"));
    assert_eq!(token_hash.len(), 64);
    assert!(
        !token_hash.contains(&token) && !stored.contains(&token),
        "the token isn't stored as it is"
    );
    assert!(!url.https().contains(token_hash.as_str()));
    let debug = format!("{url:?}");
    assert!(
        !debug.contains(&token),
        "Debug, as logs show it, leaves out the token: {debug}"
    );
}

#[laravel::test]
async fn a_changed_or_revoked_link_shows_nothing() {
    let cluster = cluster(1).await;
    let (ann, url) = cluster
        .on(0, async || {
            let ann = user_with_bookings("Ann", "ann@example.com", &["Launch"])
                .await
                .unwrap();
            let url = ann.calendar_feed_url().await.unwrap();
            (ann, url)
        })
        .await;
    let path = path_of(url.https());
    let (before_query, signature) = path.split_once("&signature=").unwrap();

    // Another token, the same signature: the signature no longer matches.
    let other_token = format!(
        "/calendar/feeds/feed.ics?token={}&signature={signature}",
        "a".repeat(40)
    );
    cluster.app().get(other_token).await.assert_status(403);
    // No signature, or a changed one.
    cluster.app().get(before_query).await.assert_status(403);
    let flipped = signature.replace(
        &signature[..1],
        if signature.starts_with('0') { "1" } else { "0" },
    );
    cluster
        .app()
        .get(format!("{before_query}&signature={flipped}"))
        .await
        .assert_status(403);

    cluster.app().get(&path).await.assert_ok();
    cluster
        .on(0, async || ann.revoke_calendar_feed().await.unwrap())
        .await;
    cluster.app().get(&path).await.assert_status(404);

    // A new link works; the old one stays dead.
    let fresh = cluster
        .on(0, async || ann.calendar_feed_url().await.unwrap())
        .await;
    assert_ne!(fresh, url);
    cluster.app().get(path_of(fresh.https())).await.assert_ok();
    cluster.app().get(&path).await.assert_status(404);

    // A deleted owner has no feed.
    cluster.on(0, async || ann.delete().await.unwrap()).await;
    cluster
        .app()
        .get(path_of(fresh.https()))
        .await
        .assert_status(404);
}

#[laravel::test]
async fn servers_asking_for_a_new_link_at_once_hand_out_the_same_one() {
    let cluster = cluster(4).await;
    let ann = cluster
        .on(0, async || {
            user_with_bookings("Ann", "ann@example.com", &[])
                .await
                .unwrap()
        })
        .await;
    for _ in 0..3 {
        cluster
            .on(0, async || ann.revoke_calendar_feed().await.unwrap())
            .await;
        let runs: Vec<_> = cluster
            .apps
            .iter()
            .map(|app| {
                let (app, ann) = (app.clone(), ann.clone());
                tokio::spawn(async move {
                    app.scope(async move || ann.calendar_feed_url().await.unwrap())
                        .await
                })
            })
            .collect();
        let mut urls = Vec::new();
        for run in runs {
            urls.push(run.await.expect("a request panicked"));
        }
        assert!(urls.windows(2).all(|pair| pair[0] == pair[1]), "{urls:?}");
        let rows = cluster
            .on(0, async || {
                db::table("calendar_feed_tokens")
                    .filter(col("owner_id").eq("1"))
                    .count()
                    .await
                    .unwrap()
            })
            .await;
        assert_eq!(rows, 1);
    }
}

#[laravel::test]
async fn links_survive_a_new_app_key_while_the_old_one_is_a_previous_key() {
    let cluster = cluster(1).await;
    let (ann, url) = cluster
        .on(0, async || {
            let ann = user_with_bookings("Ann", "ann@example.com", &["Launch"])
                .await
                .unwrap();
            let url = ann.calendar_feed_url().await.unwrap();
            (ann, url)
        })
        .await;
    let rotated = cluster.instance(|builder| {
        builder.with_envs([
            ("APP_KEY", common::app_key(2).as_str()),
            ("APP_PREVIOUS_KEYS", common::app_key(1).as_str()),
        ])
    });
    rotated.get(path_of(url.https())).await.assert_ok();
    let resigned = rotated
        .scope(async || ann.calendar_feed_url().await.unwrap())
        .await;
    rotated.get(path_of(resigned.https())).await.assert_ok();

    let forgotten = cluster.instance(|builder| builder.with_env("APP_KEY", common::app_key(2)));
    forgotten.get(path_of(url.https())).await.assert_status(403);
    // Without the old key the old link is dead, and the owner gets a new one instead of an error.
    let replaced = forgotten
        .scope(async || ann.calendar_feed_url().await.unwrap())
        .await;
    assert_ne!(replaced, url);
    forgotten.get(path_of(replaced.https())).await.assert_ok();
}

#[laravel::test]
async fn a_string_key_is_its_own_rows_feed_even_when_it_reads_as_json_or_differs_in_case() {
    let cluster = cluster(1).await;
    let (alice, others) = cluster
        .on(0, async || {
            let alice = Team::create()
                .handle("alice")
                .name("Alice's calendar")
                .await
                .unwrap();
            let alice = alice.calendar_feed_url().await.unwrap();
            let mut others = Vec::new();
            for handle in ["\"alice\"", "Alice"] {
                let name = format!("{handle}'s calendar");
                let team = Team::create().handle(handle).name(&name).await.unwrap();
                others.push((name, team.calendar_feed_url().await.unwrap()));
            }
            (alice, others)
        })
        .await;
    for (name, url) in others {
        assert_ne!(url, alice, "{name}");
        let calendar =
            laravel_calendar::parse(&cluster.app().get(path_of(url.https())).await.text()).unwrap();
        assert_eq!(calendar.get("X-WR-CALNAME"), Some(name.as_str()));
    }
}

/// Log lines, as a writer for the subscriber.
#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What `request` returns, and every span and line the application logs while it runs.
async fn logged<T>(request: impl std::future::IntoFuture<Output = T>) -> (T, String) {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::NEW)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let guard = tracing::subscriber::set_default(subscriber);
    let response = request.await;
    drop(guard);
    let logged = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    (response, logged)
}

#[laravel::test]
async fn the_feeds_token_stays_out_of_the_log() {
    let cluster = cluster(1).await;
    let url = cluster
        .on(0, async || {
            let ann = user_with_bookings("Ann", "ann@example.com", &["Launch"])
                .await
                .unwrap();
            ann.calendar_feed_url().await.unwrap()
        })
        .await;
    let token = token_of(&url);

    let (response, logged) = logged(cluster.app().get(path_of(url.https()))).await;
    response.assert_ok();
    assert!(
        logged.contains("/calendar/feeds/"),
        "the request is logged: {logged}"
    );
    assert!(!logged.contains(&token), "{logged}");
}

#[laravel::test]
async fn a_model_that_isnt_a_registered_feed_says_how_to_register_it() {
    let cluster = cluster(1).await;
    let error = cluster
        .on(0, async || {
            user_with_bookings("Ann", "ann@example.com", &[])
                .await
                .unwrap();
            let row = Unregistered::query().first_or_fail().await.unwrap();
            row.calendar_feed_url().await.unwrap_err()
        })
        .await;
    assert!(
        matches!(error.downcast_ref::<Error>(), Some(Error::FeedNotRegistered { model }) if model == "Unregistered"),
        "{error}"
    );
    assert!(
        error.to_string().contains(".feed::<Unregistered>()"),
        "{error}"
    );
}

#[laravel::test]
async fn production_doesnt_start_until_app_url_is_the_public_url() {
    let boot = async |env: &str, url: Option<&str>, provider: bool| {
        let mut builder = Application::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_envs([("APP_ENV", env), ("APP_KEY", common::app_key(1).as_str())]);
        if let Some(url) = url {
            builder = builder.with_env("APP_URL", url);
        }
        if provider {
            builder = builder.with_providers(|providers| {
                providers.add(laravel_calendar::CalendarServiceProvider::new());
            });
        }
        builder.create().boot().await
    };
    for url in [
        Some("not-a-url"),
        None,
        Some("http://localhost"),
        Some("https://"),
        Some("ftp://acme.test"),
    ] {
        let error = boot("production", url, true).await.unwrap_err().to_string();
        assert!(
            error.contains("`APP_URL` is `")
                && error.contains("set it to your application's public https:// URL, which feed links, invites and calendar uids use"),
            "{url:?}: {error}"
        );
    }
    for url in ["https://acme.test", "http://calendar.acme.test:8080/app"] {
        boot("production", Some(url), true).await.unwrap();
    }
    boot("local", Some("not-a-url"), true).await.unwrap();
    boot("testing", None, true).await.unwrap();
    boot("production", Some("not-a-url"), false).await.unwrap();
}
