use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query("CREATE TABLE ticket_limits (session_id VARCHAR(128) PRIMARY KEY, mints BIGINT NOT NULL, resets_at BIGINT NOT NULL)")
        .statement().await?;
    tx.query("CREATE INDEX ticket_limits_expiry ON ticket_limits(resets_at)")
        .statement()
        .await?;
    Ok(())
}
