use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // The SEQUENCE of each event an invite went out for, and a hash of what it said, so that an
    // update sent from any server is newer than the last one.
    tx.schema()
        .create("calendar_sequences", |table| {
            table.id();
            table.string("uid").unique();
            table.integer("sequence");
            table.char("fingerprint").length(64);
            table.timestamps();
        })
        .await
}
