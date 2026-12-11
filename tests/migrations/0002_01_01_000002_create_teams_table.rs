use laravel::db::{Driver, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Handles are case-sensitive, as random ids are, on MySQL too.
    let mysql = matches!(tx.driver(), Driver::MySql | Driver::MariaDb);
    tx.schema()
        .create("teams", |table| {
            let handle = table.string("handle");
            if mysql {
                handle.collation("utf8mb4_bin");
            }
            handle.primary();
            table.string("name");
        })
        .await
}
