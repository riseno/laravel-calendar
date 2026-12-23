use laravel::db::{Driver, Transaction};
use laravel_organization::rls;

/// Row-level security on the family's tables, and the role the application connects as: not a
/// superuser, and without BYPASSRLS, so the policies hold for it.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for table in ["households", "outings"] {
        rls::enable(tx, table).await?;
    }
    if tx.driver() != Driver::Postgres {
        return Ok(());
    }
    // Roles are the server's, and the tests' databases make it at once...
    tx.query(
        "DO $$ BEGIN
            IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'calendar_app') THEN
                CREATE ROLE calendar_app LOGIN PASSWORD 'password' NOSUPERUSER NOBYPASSRLS;
            END IF;
        EXCEPTION WHEN duplicate_object OR unique_violation THEN
            PERFORM FROM pg_roles WHERE rolname = 'calendar_app';
        END $$",
    )
    .statement()
    .await?;
    for grant in [
        "GRANT USAGE ON SCHEMA public TO calendar_app",
        "GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO calendar_app",
        "GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO calendar_app",
    ] {
        tx.query(grant).statement().await?;
    }
    Ok(())
}
