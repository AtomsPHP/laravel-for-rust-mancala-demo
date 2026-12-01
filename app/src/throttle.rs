use axum::http::{HeaderMap, HeaderValue};
use laravel::db;

/// Each session's minute starts with its first mint. Rejections neither extend
/// the window nor consume a ticket. Concurrent tabs share the same SQL count.
pub async fn claim(session_id: String, limit: u32) -> laravel::Result<(bool, HeaderMap)> {
    let limit = i64::from(limit);
    db::transaction(async |tx| {
        tx.query("DELETE FROM ticket_limits WHERE resets_at <= unixepoch()")
            .delete().await?;
        let accepted = tx.query(
            "INSERT INTO ticket_limits VALUES (?, 1, unixepoch()+60)
             ON CONFLICT(session_id) DO UPDATE SET mints=mints+1 WHERE mints < ?"
        ).bind(session_id.clone()).bind(limit).update().await? > 0;
        let row = tx.query(
            "SELECT mints, resets_at, resets_at-unixepoch() AS retry FROM ticket_limits WHERE session_id=?"
        ).bind(session_id.clone()).select_one().await?.expect("ticket window exists in this transaction");
        let used: i64 = row.try_get("mints")?;
        let mut headers = HeaderMap::new();
        headers.insert("x-ratelimit-limit", HeaderValue::from(limit));
        headers.insert("x-ratelimit-remaining", HeaderValue::from((limit-used).max(0)));
        if !accepted {
            headers.insert("retry-after", HeaderValue::from(row.try_get::<i64>("retry")?.max(1)));
            headers.insert("x-ratelimit-reset", HeaderValue::from(row.try_get::<i64>("resets_at")?));
        }
        Ok((accepted, headers))
    }).await
}
