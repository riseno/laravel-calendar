use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // The laravel-organization organization a link was made in, which its feed is read inside: `0`
    // outside one, and always without the `organization` feature. An owner has one link in each,
    // as a user in two organizations sees each one's rows.
    tx.schema()
        .alter("calendar_feed_tokens", |table| {
            table.big_integer("organization_id").default(0);
            table.drop_unique(["owner_type", "owner_id"]);
            table.unique(["owner_type", "owner_id", "organization_id"]);
        })
        .await
}
