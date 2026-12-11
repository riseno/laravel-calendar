use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("users", |table| {
            table.id();
            table.string("name");
            table.string("email");
            table.timestamps();
        })
        .await?;
    tx.schema()
        .create("bookings", |table| {
            table.id();
            table.foreign_id("user_id");
            table.string("title");
            table.timestamp("starts_at");
            table.timestamp("ends_at");
            table.timestamps();
        })
        .await
}
