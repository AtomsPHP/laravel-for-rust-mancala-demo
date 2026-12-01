use atoms_guest::{Context, Error, Result, Value, json};

pub async fn handle(ctx: Context, event: Value) -> Result<Value> {
    if event["kind"] != "invoke" {
        return Ok(Value::Null);
    }
    let db = ctx.db();
    let args = event["args"]
        .as_array()
        .ok_or_else(|| Error::domain("Missing arguments"))?;
    match event["method"].as_str() {
        Some("register") => {
            db.execute("INSERT INTO games (game_id, status, expires_at) VALUES (?, 'waiting', ?)
                        ON CONFLICT(game_id) DO NOTHING", args)?;
        }
        Some("updateStatus") => {
            db.execute("UPDATE games SET status=?2, expires_at=coalesce(?3,expires_at)
                        WHERE game_id=?1 AND (status NOT IN ('finished','expired') OR ?2='expired')", args)?;
        }
        Some("randomActive") => return db.transaction(|tx| {
            tx.execute("DELETE FROM games WHERE julianday(expires_at) <= julianday('now') OR status IN ('finished','expired')", &[])?;
            let rows = tx.query("SELECT game_id FROM games WHERE status='active' ORDER BY random() LIMIT max(0,?)", args)?;
            Ok(json!(rows.iter().map(|r| &r["game_id"]).collect::<Vec<_>>()))
        }),
        _ => return Err(Error::new("method_not_found", "Unknown directory method")),
    }
    Ok(Value::Null)
}

atoms_guest::export_atom!(handle, "../atom.json");
