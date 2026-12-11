//! The `SEQUENCE` of each event an invite went out for (RFC 5546 §2.1.4), kept in the database
//! so that an update from any server is newer than the last one.

use laravel::db::{self, col, values};

const TABLE: &str = "calendar_sequences";

#[derive(db::FromRow)]
struct Row {
    sequence: i32,
    fingerprint: String,
}

/// The sequence number of the event `uid` saying `fingerprint`: 0 the first time, one more each
/// time what it says changes, the same while it doesn't. The upsert locks the row, so servers
/// sending at once take turns, and two different changes never get the same number.
pub(crate) async fn next(uid: &str, fingerprint: &str) -> laravel::Result<i32> {
    let (uid, fingerprint) = (uid.to_owned(), fingerprint.to_owned());
    db::transaction_with_attempts(5, async move |_| {
        let now = laravel::now().timestamp();
        db::table(TABLE)
            .upsert(
                values! { uid: &uid, sequence: 0, fingerprint: &fingerprint, created_at: now, updated_at: now },
                ["uid"],
                ["updated_at"],
            )
            .await?;
        let row: Row = db::table(TABLE)
            .select(["sequence", "fingerprint"])
            .filter(col("uid").eq(&uid))
            .lock_for_update()
            .first()
            .await?
            .ok_or_else(|| laravel::Error::msg(format!("the sequence of `{uid}` vanished")))?;
        if row.fingerprint == fingerprint {
            return Ok(row.sequence);
        }
        let sequence = row.sequence + 1;
        db::table(TABLE)
            .filter(col("uid").eq(&uid))
            .update(values! { sequence: sequence, fingerprint: &fingerprint, updated_at: now })
            .await?;
        Ok(sequence)
    })
    .await
}

/// Whether an invite ever went out for the event `uid`.
#[cfg_attr(
    not(feature = "ticketing"),
    allow(dead_code, reason = "the ticketing listeners ask")
)]
pub(crate) async fn exists(uid: &str) -> laravel::Result<bool> {
    Ok(db::table(TABLE).filter(col("uid").eq(uid)).count().await? > 0)
}
