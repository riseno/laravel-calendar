use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // One private feed per owner. The token is kept as its SHA-256, which a request is looked up
    // by, and encrypted with the application key, so the owner's page can show the link again.
    tx.schema()
        .create("calendar_feed_tokens", |table| {
            table.id();
            table.string("owner_type").length(64);
            table.string("owner_id").length(64);
            table.char("token_hash").length(64).unique();
            table.text("token");
            table.timestamps();
            table.unique(["owner_type", "owner_id"]);
        })
        .await
}
