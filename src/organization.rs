//! The `organization` feature: a private feed's link keeps the laravel-organization organization
//! it was made in, and its feed is read inside that organization, under its guard and row-level
//! security. The links are central, as the organizations are. Without the feature, every link is
//! organization `0`, which is outside any.

#[cfg(feature = "organization")]
mod tenancy {
    use std::future::IntoFuture;

    use laravel::db::{self, col};
    use laravel::event::Event as Dispatched;
    use laravel_organization::{Error, Organization, OrganizationPurged};

    use crate::models::feed::TABLE;

    /// The current organization's key, `0` outside one.
    pub(crate) fn current() -> i64 {
        Organization::current().map_or(0, |organization| organization.id)
    }

    /// Refuses a link to a scoped model's row outside any organization, as its feed is read inside
    /// the organization the link is made in.
    pub(crate) fn needed(scoped: bool, organization: i64) -> laravel::Result<()> {
        if scoped && organization == 0 {
            return Err(Error::NoCurrentOrganization.into());
        }
        Ok(())
    }

    /// Runs `work` on the central database, which keeps the links, from an organization with a
    /// database of its own too.
    pub(crate) async fn central<F: IntoFuture>(work: impl FnOnce() -> F) -> F::Output {
        laravel_organization::central(work).await
    }

    /// Runs `work` inside organization `id`, as `execute` does, or outside any for `0`. The
    /// organization is read again on each request, as `InOrganization` reads a job's: a trashed or
    /// deleted one's feeds are gone, `None`, and a suspended one's refused.
    pub(crate) async fn within<T, F>(
        id: i64,
        work: impl FnOnce() -> F,
    ) -> laravel::Result<Option<T>>
    where
        F: IntoFuture<Output = laravel::Result<Option<T>>>,
    {
        if id == 0 {
            return work().await;
        }
        let found = central(|| {
            Organization::query()
                .filter(Organization::id.eq(id))
                .first()
        })
        .await?;
        let Some(organization) = found.filter(|organization| !organization.trashed()) else {
            return Ok(None);
        };
        if organization.suspended() {
            return Err(Error::Suspended {
                organization: organization.name,
            }
            .into());
        }
        organization.execute(work).await
    }

    /// Deletes a purged organization's links, so nothing is left that names it.
    pub(crate) async fn purged(purged: Dispatched<OrganizationPurged>) -> laravel::Result<()> {
        let id = purged.organization.id;
        central(|| {
            db::table(TABLE)
                .filter(col("organization_id").eq(id))
                .delete()
        })
        .await?;
        Ok(())
    }
}

#[cfg(not(feature = "organization"))]
mod tenancy {
    use std::future::IntoFuture;

    pub(crate) fn current() -> i64 {
        0
    }

    pub(crate) fn needed(_: bool, _: i64) -> laravel::Result<()> {
        Ok(())
    }

    pub(crate) async fn central<F: IntoFuture>(work: impl FnOnce() -> F) -> F::Output {
        work().await
    }

    pub(crate) async fn within<T, F>(_: i64, work: impl FnOnce() -> F) -> laravel::Result<Option<T>>
    where
        F: IntoFuture<Output = laravel::Result<Option<T>>>,
    {
        work().await
    }
}

#[cfg(feature = "organization")]
pub(crate) use tenancy::purged;
pub(crate) use tenancy::{central, current, needed, within};
