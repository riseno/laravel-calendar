//! Private feeds: each owner's token, kept as its SHA-256 and encrypted with the application key.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

use laravel::crypt;
use laravel::db::{self, col, values};
use laravel::model::Model;
use sha2::{Digest, Sha256};

use crate::{Calendar, Error, FeedUrl};

pub(crate) const TABLE: &str = "calendar_feed_tokens";

/// A model whose rows each have a private calendar feed, such as your `User` with their bookings.
/// Implement `calendar_feed`, register the model with
/// [`CalendarServiceProvider::feed`](crate::CalendarServiceProvider::feed), and give each user
/// their link with [`calendar_feed_url`](Self::calendar_feed_url).
///
/// ```no_run
/// use laravel::model::model;
/// use laravel_calendar::{Calendar, CalendarFeed, Event};
///
/// #[model]
/// pub struct User {
///     pub id: i64,
///     pub name: String,
/// }
///
/// impl CalendarFeed for User {
///     async fn calendar_feed(&self) -> laravel::Result<Calendar> {
///         // Read this user's bookings from the database here...
///         Ok(Calendar::create(format!("{}'s bookings", self.name)))
///     }
/// }
///
/// # async fn example(user: User) -> laravel::Result<()> {
/// let url = user.calendar_feed_url().await?;
/// println!("Subscribe at {}", url.webcal());
/// # Ok(()) }
/// ```
pub trait CalendarFeed: Model {
    /// The calendar this row's feed shows. It runs on every request for the feed, so the feed
    /// shows what the database holds then.
    fn calendar_feed(&self) -> impl Future<Output = laravel::Result<Calendar>> + Send;

    /// The private link to this row's feed: a signed URL with a random token, the same each time
    /// until [`revoke_calendar_feed`](Self::revoke_calendar_feed).
    ///
    /// ```no_run
    /// # async fn example(user: impl laravel_calendar::CalendarFeed) -> laravel::Result<()> {
    /// let url = user.calendar_feed_url().await?;
    /// let apple = url.webcal(); // webcal://acme.test/calendar/feeds/...
    /// let google = url.https(); // for "From URL" in Google Calendar
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the model isn't registered with `CalendarServiceProvider::new().feed::<M>()`,
    /// the database can't be reached, or there's no `APP_KEY` to sign and encrypt with.
    fn calendar_feed_url(&self) -> impl Future<Output = laravel::Result<FeedUrl>> + Send {
        let owner = Owner::of(self);
        async move { owner.url().await }
    }

    /// Stops this row's feed link working. The next [`calendar_feed_url`](Self::calendar_feed_url)
    /// makes a new one, which subscribers need to add again.
    ///
    /// ```no_run
    /// # async fn example(user: impl laravel_calendar::CalendarFeed) -> laravel::Result<()> {
    /// user.revoke_calendar_feed().await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// Fails when the database can't be reached.
    fn revoke_calendar_feed(&self) -> impl Future<Output = laravel::Result<()>> + Send {
        let owner = Owner::of(self);
        async move {
            owner.rows().delete().await?;
            Ok(())
        }
    }
}

type Loaded = Pin<Box<dyn Future<Output = laravel::Result<Option<Calendar>>> + Send>>;
type Loader = fn(String) -> Loaded;

/// The models whose feeds the application serves, by morph name.
#[derive(Clone, Default)]
pub(crate) struct Feeds(pub(crate) HashMap<&'static str, Loader>);

/// The morph name of `M` and how to load a row's calendar from its key.
pub(crate) fn loader<M: CalendarFeed>() -> (&'static str, Loader) {
    (M::META.morph, |key| Box::pin(load::<M>(key)))
}

async fn load<M: CalendarFeed>(key: String) -> laravel::Result<Option<Calendar>> {
    // The key as it was written (strings, UUIDs, ULIDs), else as a number. String first: a string
    // key that reads as JSON, such as `"alice"` with its quotes, is still that row's own.
    let key: M::Key =
        serde_json::from_value(key.clone().into()).or_else(|_| serde_json::from_str(&key))?;
    let mut query = db::table(M::META.table).filter(M::META.key.eq(key));
    if let Some(connection) = M::META.connection {
        query = query.connection(connection);
    }
    let Some(owner) = query.first::<M>().await? else {
        return Ok(None);
    };
    Ok(Some(owner.calendar_feed().await?))
}

pub(crate) fn hash(token: &str) -> String {
    hex::encode(Sha256::digest(token))
}

#[derive(db::FromRow)]
pub(crate) struct OwnerRow {
    pub owner_type: String,
    pub owner_id: String,
}

#[derive(db::FromRow)]
struct TokenRow {
    token: String,
}

struct Owner {
    kind: &'static str,
    model: &'static str,
    key: String,
}

impl Owner {
    fn of<M: Model>(model: &M) -> Self {
        Self {
            kind: M::META.morph,
            model: M::META.name,
            key: M::META.key.get(model).to_string(),
        }
    }

    fn rows(&self) -> db::Builder {
        db::table(TABLE).filter(col("owner_type").eq(self.kind) & col("owner_id").eq(&self.key))
    }

    async fn url(&self) -> laravel::Result<FeedUrl> {
        let registered = laravel::resolve::<Feeds>()
            .await
            .is_ok_and(|feeds| feeds.0.contains_key(self.kind));
        if !registered {
            return Err(Error::FeedNotRegistered {
                model: self.model.to_owned(),
            }
            .into());
        }
        let token = self.token().await?;
        Ok(FeedUrl::new(laravel::url::signed_route(
            crate::http::feed,
            [("token", token)],
        )?))
    }

    async fn token(&self) -> laravel::Result<String> {
        if let Some(row) = self.rows().select(["token"]).first::<TokenRow>().await? {
            match crypt::decrypt_string(&row.token) {
                // Encrypted with a key the application no longer has, so its link fails its
                // signature too: it's replaced. Without any key, the error stands.
                Err(error) if error.downcast_ref::<crypt::DecryptError>().is_some() => {
                    self.rows()
                        .filter(col("token").eq(&row.token))
                        .delete()
                        .await?;
                }
                token => return token,
            }
        }
        let token = laravel::str::random(40);
        let (token_hash, encrypted) = (hash(&token), crypt::encrypt_string(&token)?);
        // MySQL can deadlock servers inserting the same owner at once: the loser tries again.
        db::transaction_with_attempts(5, async |_| {
            let now = laravel::now().timestamp();
            db::table(TABLE)
                .insert_or_ignore(values! {
                    owner_type: self.kind,
                    owner_id: &self.key,
                    token_hash: &token_hash,
                    token: &encrypted,
                    created_at: now,
                    updated_at: now,
                })
                .await
        })
        .await?;
        // A request at the same moment may have made the owner's token first: theirs counts.
        let row = self
            .rows()
            .select(["token"])
            .first::<TokenRow>()
            .await?
            .ok_or_else(|| laravel::Error::msg("the calendar feed's token wasn't stored"))?;
        crypt::decrypt_string(&row.token)
    }
}
