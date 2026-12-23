//! Private feeds of laravel-organization's organizations: a family's household, a scoped model,
//! read inside its organization as the application's role that isn't a superuser and has no
//! BYPASSRLS, with row-level security required on PostgreSQL. On MySQL and SQLite the guard keeps
//! the families apart alone.

#![cfg(feature = "organization")]

mod common;

use common::families::{Household, Outing};
use common::{Cluster, User, cluster_with, configure_on, path_of};
use laravel::auth::Authenticatable;
use laravel::db::{self, col};
use laravel::foundation::ApplicationBuilder;
use laravel::hash::PasswordHash;
use laravel::model::create;
use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_calendar::{CalendarFeed, FeedUrl};
use laravel_organization::{HasOrganizations, Organization, OrganizationServiceProvider};

laravel::db::migrations!(fn family_migrations = "tests/organization-migrations");

impl Authenticatable for User {
    type Id = i64;

    fn auth_id(&self) -> i64 {
        self.id
    }

    fn auth_password(&self) -> Option<&PasswordHash> {
        None
    }

    fn remember_token(&self) -> Option<&str> {
        None
    }
}

impl HasOrganizations for User {}

fn postgres() -> bool {
    std::env::var("TEST_DATABASE_URL").is_ok_and(|url| url.starts_with("postgres"))
}

fn families_app(url: &str) -> ApplicationBuilder {
    configure_on(url)
        .with_migrations(family_migrations())
        .with_providers(|providers| {
            providers.add(OrganizationServiceProvider::<User>::new().row_level_security());
        })
}

/// The database, migrated by its owner, and the application connected as `calendar_app` on
/// PostgreSQL, which refuses to start unless row-level security protects every scoped table.
async fn families() -> (Cluster, Application) {
    let cluster = cluster_with(1, families_app).await;
    let (url, required) = if postgres() {
        let url = cluster
            .url
            .replacen("://postgres:password@", "://calendar_app:password@", 1);
        (url, "true")
    } else {
        (cluster.url.clone(), "false")
    };
    let app = families_app(&url)
        .with_env("ORGANIZATION_REQUIRE_RLS", required)
        .create();
    app.boot().await.expect("the application starts");
    (cluster, app)
}

/// A family with its home and the home's outings, and the home's feed link, made inside it.
async fn family(name: &str, outings: &[&str]) -> (Organization, Household, FeedUrl) {
    let owner = User::create()
        .name(name)
        .email(format!("{name}@example.com"))
        .await
        .unwrap();
    let family = create!(Organization {
        name,
        owner_id: owner.id
    })
    .await
    .unwrap();
    let (home, url) = family
        .execute(|| async {
            let home = create!(Household {
                name: format!("{name}' home")
            })
            .await?;
            let starts: Timestamp = "2026-12-14T10:00:00Z".parse()?;
            for title in outings {
                create!(Outing {
                    household_id: home.id,
                    title: *title,
                    starts_at: starts
                })
                .await?;
            }
            let url = home.calendar_feed_url().await?;
            Ok((home, url))
        })
        .await
        .unwrap();
    (family, home, url)
}

fn titles(ics: &str) -> Vec<String> {
    laravel_calendar::parse(ics)
        .unwrap()
        .events()
        .iter()
        .map(|event| event.get("SUMMARY").unwrap().to_owned())
        .collect()
}

#[laravel::test]
async fn a_households_feed_is_read_inside_its_organization() {
    let (_cluster, app) = families().await;
    let ((_, _, smiths), (_, _, joneses)) = app
        .scope(async || {
            (
                family("Smiths", &["Zoo", "Swimming"]).await,
                family("Joneses", &["Dentist"]).await,
            )
        })
        .await;

    // A calendar app fetches each link outside any organization...
    let response = app.get(path_of(smiths.https())).await;
    let ics = response.assert_ok().text();
    assert_eq!(titles(&ics), ["Zoo", "Swimming"]);
    assert_eq!(
        laravel_calendar::parse(&ics).unwrap().get("X-WR-CALNAME"),
        Some("Smiths' home")
    );
    let ics = app.get(path_of(joneses.https())).await.assert_ok().text();
    assert_eq!(titles(&ics), ["Dentist"]);
}

#[laravel::test]
async fn a_reset_link_answers_404_and_its_new_link_works() {
    let (_cluster, app) = families().await;
    let (smiths, home, old) = app.scope(async || family("Smiths", &["Zoo"]).await).await;
    app.get(path_of(old.https())).await.assert_ok();

    // Reset in one request, as a home's settings page does it...
    let new = app
        .scope(async || {
            smiths
                .execute(|| async {
                    home.revoke_calendar_feed().await?;
                    home.calendar_feed_url().await
                })
                .await
                .unwrap()
        })
        .await;
    assert_ne!(new, old);
    app.get(path_of(old.https())).await.assert_status(404);
    let ics = app.get(path_of(new.https())).await.assert_ok().text();
    assert_eq!(titles(&ics), ["Zoo"]);
}

#[laravel::test]
async fn a_link_shows_only_its_own_organizations_rows() {
    let (_cluster, app) = families().await;
    let (smiths, joneses, slipped) = app
        .scope(async || {
            let (smiths, smiths_home, _) = family("Smiths", &["Zoo"]).await;
            let (joneses, _, _) = family("Joneses", &["Dentist"]).await;
            // The Smiths' home, read across organizations, given a link inside the Joneses'...
            let slipped = joneses
                .execute(|| smiths_home.calendar_feed_url())
                .await
                .unwrap();
            (smiths, joneses, slipped)
        })
        .await;
    // ...is read inside the Joneses', where the Smiths' home isn't.
    app.get(path_of(slipped.https())).await.assert_status(404);

    // A model that isn't scoped, a user here, has a link in each organization it's made in.
    let (ann, in_smiths, in_joneses) = app
        .scope(async || {
            let ann = User::create()
                .name("Ann")
                .email("ann@example.com")
                .await
                .unwrap();
            let in_smiths = smiths.execute(|| ann.calendar_feed_url()).await.unwrap();
            let in_joneses = joneses.execute(|| ann.calendar_feed_url()).await.unwrap();
            (ann, in_smiths, in_joneses)
        })
        .await;
    assert_ne!(in_smiths, in_joneses);
    app.scope(async || smiths.execute(|| ann.revoke_calendar_feed()).await.unwrap())
        .await;
    app.get(path_of(in_smiths.https())).await.assert_status(404);
    app.get(path_of(in_joneses.https())).await.assert_ok();

    let rows = app
        .scope(async || {
            db::table("calendar_feed_tokens")
                .order_by(col("id"))
                .pluck::<i64>("organization_id")
                .await
                .unwrap()
        })
        .await;
    assert_eq!(rows, [smiths.id, joneses.id, joneses.id, joneses.id]);
}

#[laravel::test]
async fn a_trashed_suspended_or_purged_organizations_feeds_close() {
    let (_cluster, app) = families().await;
    let (mut smiths, _, url) = app.scope(async || family("Smiths", &["Zoo"]).await).await;
    let feed = path_of(url.https());

    app.scope(async || smiths.trash().await.unwrap()).await;
    app.get(&feed).await.assert_status(404);
    app.scope(async || smiths.restore().await.unwrap()).await;
    app.get(&feed).await.assert_ok();

    app.scope(async || smiths.suspend().await.unwrap()).await;
    let refused = app.get(&feed).await;
    refused.assert_status(403);
    assert!(
        refused.text().contains("Smiths is suspended"),
        "{}",
        refused.text()
    );
    app.scope(async || smiths.unsuspend().await.unwrap()).await;
    app.get(&feed).await.assert_ok();

    let left = app
        .scope(async || {
            laravel::storage::fake("local").unwrap();
            smiths.purge().await.unwrap();
            db::table("calendar_feed_tokens").count().await.unwrap()
        })
        .await;
    assert_eq!(left, 0, "the purge deletes its links");
    app.get(&feed).await.assert_status(404);
}

#[laravel::test]
async fn a_scoped_models_link_is_made_inside_its_organization() {
    let (_cluster, app) = families().await;
    let error = app
        .scope(async || {
            let (_, home, _) = family("Smiths", &[]).await;
            home.calendar_feed_url().await.unwrap_err()
        })
        .await;
    assert!(
        matches!(
            error.downcast_ref::<laravel_organization::Error>(),
            Some(laravel_organization::Error::NoCurrentOrganization)
        ),
        "{error}"
    );
}
