//! The `SEQUENCE` of each event an invite went out for (RFC 5546 §2.1.4), kept in the database
//! so that an update from any server is newer than the last one.

use std::collections::{BTreeMap, BTreeSet};

use laravel::db::{self, col, values};

const TABLE: &str = "calendar_sequences";

#[derive(db::FromRow)]
struct Row {
    uid: String,
    sequence: i32,
    fingerprint: String,
}

/// The sequence number of each event, by uid, saying its fingerprint: 0 the first time, one more
/// each time what it says changes, the same while it doesn't. The upsert locks the rows, so
/// servers sending at once take turns, and two different changes never get the same number. It's
/// an upsert, a select and an update for any number of events.
pub(crate) async fn next(
    fingerprints: BTreeMap<String, String>,
) -> laravel::Result<BTreeMap<String, i32>> {
    if fingerprints.is_empty() {
        return Ok(BTreeMap::new());
    }
    db::transaction_with_attempts(5, async move |_| {
        let now = laravel::now().timestamp();
        // In uid order, so that servers lock the rows they share in the same order.
        let inserts: Vec<_> = fingerprints
            .iter()
            .map(|(uid, fingerprint)| {
                values! { uid: uid, sequence: 0, fingerprint: fingerprint, created_at: now, updated_at: now }
            })
            .collect();
        db::table(TABLE)
            .upsert(inserts, ["uid"], ["updated_at"])
            .await?;
        let locked = || {
            db::table(TABLE)
                .select(["uid", "sequence", "fingerprint"])
                .lock_for_update()
        };
        let mut rows: BTreeMap<String, Row> = locked()
            .filter(col("uid").is_in(fingerprints.keys()))
            .get::<Row>()
            .await?
            .into_iter()
            .map(|row| (row.uid.clone(), row))
            .collect();
        let mut sequences = BTreeMap::new();
        let mut changed = Vec::new();
        for (uid, fingerprint) in &fingerprints {
            // Under a collation that ignores case and accents, as MySQL's does, the row can be
            // under another spelling of the uid.
            let row = match rows.remove(uid) {
                Some(row) => row,
                None => locked()
                    .filter(col("uid").eq(uid))
                    .first::<Row>()
                    .await?
                    .ok_or_else(|| {
                        laravel::Error::msg(format!("the sequence of `{uid}` vanished"))
                    })?,
            };
            let mut sequence = row.sequence;
            if row.fingerprint != *fingerprint {
                sequence += 1;
                changed.push(values! { uid: uid, sequence: sequence, fingerprint: fingerprint, created_at: now, updated_at: now });
            }
            sequences.insert(uid.clone(), sequence);
        }
        if !changed.is_empty() {
            db::table(TABLE)
                .upsert(changed, ["uid"], ["sequence", "fingerprint", "updated_at"])
                .await?;
        }
        Ok(sequences)
    })
    .await
}

/// Which of `uids` an invite ever went out for.
#[cfg_attr(
    not(feature = "ticketing"),
    allow(dead_code, reason = "the ticketing listeners ask")
)]
pub(crate) async fn invited(uids: Vec<String>) -> laravel::Result<BTreeSet<String>> {
    let invited = db::table(TABLE)
        .filter(col("uid").is_in(uids))
        .pluck::<String>("uid");
    Ok(invited.await?.into_iter().collect())
}
