use axum::http::{HeaderMap, HeaderValue};
use laravel::db;
use time::OffsetDateTime;

/// Tabs in a session share a fixed one-minute window starting with the first mint.
pub async fn claim(session_id: String, limit: u32) -> laravel::Result<(bool, HeaderMap)> {
    let conn = db::default_connection()?;
    let now = OffsetDateTime::now_utc().unix_timestamp();
    // Release the expiry index locks before reserving a session's counter.
    conn.query("DELETE FROM ticket_limits WHERE resets_at <= ?")
        .bind(now)
        .delete()
        .await?;

    let open_window = match conn.driver() {
        db::Driver::MySql | db::Driver::MariaDb => {
            "INSERT INTO ticket_limits (session_id, mints, resets_at) VALUES (?, 0, ?)
             ON DUPLICATE KEY UPDATE session_id = ticket_limits.session_id"
        }
        _ => {
            "INSERT INTO ticket_limits (session_id, mints, resets_at) VALUES (?, 0, ?)
             ON CONFLICT (session_id) DO NOTHING"
        }
    };

    let (accepted, used, resets_at) = db::transaction(async |tx| {
        tx.query(open_window)
            .bind(session_id.clone())
            .bind(now + 60)
            .statement()
            .await?;
        let accepted = tx
            .query("UPDATE ticket_limits SET mints = mints + 1 WHERE session_id = ? AND mints < ?")
            .bind(session_id.clone())
            .bind(i64::from(limit))
            .update()
            .await?
            == 1;
        let row = tx
            .query("SELECT mints, resets_at FROM ticket_limits WHERE session_id = ?")
            .bind(session_id.clone())
            .select_one()
            .await?
            .expect("the transaction owns the ticket window");
        Ok((
            accepted,
            row.try_get::<i64>("mints")?,
            row.try_get::<i64>("resets_at")?,
        ))
    })
    .await?;

    let mut headers = HeaderMap::new();
    headers.insert("x-ratelimit-limit", HeaderValue::from(limit));
    headers.insert(
        "x-ratelimit-remaining",
        HeaderValue::from((i64::from(limit) - used).max(0)),
    );
    if !accepted {
        headers.insert("retry-after", HeaderValue::from((resets_at - now).max(1)));
        headers.insert("x-ratelimit-reset", HeaderValue::from(resets_at));
    }
    Ok((accepted, headers))
}
