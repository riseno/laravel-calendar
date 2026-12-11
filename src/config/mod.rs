//! The package's one setting, `CALENDAR_UID_DOMAIN`, and the check that `APP_URL` is a public URL
//! in production.

use laravel::config::{Config, Env};

/// What the provider reads from the environment.
pub(crate) struct Settings {
    /// The domain the package's uids end in, from `CALENDAR_UID_DOMAIN`.
    uid_domain: Option<String>,
}

impl Settings {
    pub(crate) fn from_env(env: &Env) -> Self {
        Self {
            uid_domain: env.get("CALENDAR_UID_DOMAIN"),
        }
    }
}

/// The domain the package's uids end in: `CALENDAR_UID_DOMAIN`, else `APP_URL`'s host, and
/// `localhost` outside an application.
pub(crate) fn uid_domain() -> String {
    if laravel::context::Context::current().is_none() {
        return "localhost".to_owned();
    }
    let config = laravel::config();
    config
        .get::<Settings>()
        .and_then(|settings| settings.uid_domain.clone())
        .unwrap_or_else(|| host(&config.app.url).to_owned())
}

/// The host of a URL: `acme.test` for `https://acme.test:8443/calendar`.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', ':', '?', '#']).next().unwrap_or_default()
}

/// In production, `APP_URL` is the public URL that feed links, invites and uids are made from, so
/// the application doesn't start without one.
pub(crate) fn check_app_url(config: &Config) -> laravel::Result<()> {
    let url = &config.app.url;
    let web = url.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
    });
    if !config.app.env.is_production() || (web && !matches!(host(url), "" | "localhost")) {
        return Ok(());
    }
    Err(laravel::Error::msg(format!(
        "`APP_URL` is `{url}`: set it to your application's public https:// URL, which feed links, invites and calendar uids use."
    )))
}
