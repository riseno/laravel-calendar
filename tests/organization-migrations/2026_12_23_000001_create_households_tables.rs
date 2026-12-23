use laravel::db::Transaction;

/// A family's homes and their outings, each row an organization's.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("households", |table| {
            table.id();
            table.big_integer("organization_id");
            table.string("name");
        })
        .await?;
    tx.schema()
        .create("outings", |table| {
            table.id();
            table.big_integer("organization_id");
            table.foreign_id("household_id");
            table.string("title");
            table.timestamp("starts_at");
        })
        .await
}
