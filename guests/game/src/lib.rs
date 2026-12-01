mod board;

use atoms_guest::{Context, Error, Result, Value, json};
use board::Board;
use serde::Deserialize;

const EXPIRY: &str = "expire-game";
const JOB: &str = "UpdateGameListing";

struct Game<'a> {
    ctx: &'a Context,
    id: &'a str,
}

impl Game<'_> {
    fn snapshot(&self) -> Result<Value> {
        let rows = self.ctx.db().query(
            "SELECT status, board, turn, revision, winner, created_at, expires_at,
                    (SELECT count(*) FROM players) AS players FROM game",
            &[],
        )?;
        let Some(mut state) = rows.into_iter().next() else {
            return Ok(json!({"status":"missing"}));
        };
        let board = read_board(&state)?;
        let object = state
            .as_object_mut()
            .ok_or_else(|| Error::domain("Invalid game row"))?;
        object.remove("board");
        object.insert("pits".into(), json!(board.pits));
        object.insert("stores".into(), json!(board.stores));
        object.insert("id".into(), json!(self.id));
        Ok(state)
    }

    fn create(&self, creator: &Value, expiry: &Value) -> Result<Value> {
        self.ctx.db().transaction(|tx| {
            if !tx.query("SELECT id FROM game", &[])?.is_empty() {
                return Err(Error::domain("game_already_exists"));
            }
            let due = tx.query(
                "SELECT CAST(round(unixepoch(?, 'subsec') * 1000) AS INTEGER) AS ms",
                std::slice::from_ref(expiry),
            )?[0]["ms"]
                .as_i64()
                .ok_or_else(|| Error::domain("Invalid game expiry"))?;
            tx.execute(
                "INSERT INTO game(id, board, expires_at) VALUES (1,?,?)",
                &[json!(json!(Board::opening()).to_string()), expiry.clone()],
            )?;
            tx.execute(
                "INSERT INTO players VALUES (0,?)",
                std::slice::from_ref(creator),
            )?;
            self.ctx.schedule(EXPIRY, due)
        })?;
        self.snapshot()
    }

    fn queue_listing(&self, status: &str, expires_at: &Value) {
        let args = json!({"gameId":self.id, "status":status, "expiresAt":expires_at});
        // Discovery is best effort. A callback failure must never undo a turn.
        let _ = self.ctx.dispatch(JOB, args.as_object().unwrap());
    }

    fn expire_if_due(&self, timer_fired: bool) -> Result<()> {
        // SQL runs on the host's SQLite clock, including the first turn after eviction.
        let expired = self.ctx.db().transaction(|tx| {
            let changed = tx.execute(
                "UPDATE game SET status='expired', turn=NULL, board=?
                 WHERE status <> 'expired' AND (? OR julianday(expires_at) <= julianday('now'))",
                &[
                    json!(r#"{"pits":[],"stores":[0,0]}"#),
                    json!(i64::from(timer_fired)),
                ],
            )?;
            if changed > 0 {
                tx.execute("DELETE FROM connections", &[])?;
                tx.execute("DELETE FROM players", &[])?;
            }
            Ok(changed > 0)
        })?;
        if expired {
            self.ctx.broadcast("game", &json!({"kind":"expired"}))?;
            self.queue_listing("expired", &json!(""));
        }
        Ok(())
    }

    fn connect(&self, conn: &str, params: &Value) -> Result<()> {
        self.expire_if_due(false)?;
        let client = params["client_id"].as_str().unwrap_or("").trim();
        let status = self.ctx.db().query("SELECT status FROM game", &[])?;
        if client.is_empty() || status.is_empty() {
            self.error(conn, "game_not_found", None)?;
            return self.ctx.close(conn, 4404, "Game not found");
        }
        if status[0]["status"] == "expired" {
            self.error(conn, "game_expired", None)?;
            return self.ctx.close(conn, 4408, "Game expired");
        }
        let (seat, started) = self.ctx.db().transaction(|tx| {
            if params["mode"] == "observe" {
                return Ok((None, false));
            }
            let existing = tx.query(
                "SELECT seat FROM players WHERE client_id=?",
                &[json!(client)],
            )?;
            let mut seat = existing.first().and_then(|r| r["seat"].as_i64());
            let started = seat.is_none() && status[0]["status"] == "waiting";
            if started {
                tx.execute("INSERT INTO players VALUES (1,?)", &[json!(client)])?;
                tx.execute("UPDATE game SET status='active'", &[])?;
                seat = Some(1);
            }
            if let Some(s) = seat {
                tx.execute(
                    "INSERT INTO connections VALUES (?,?)",
                    &[json!(conn), json!(s)],
                )?;
            }
            Ok((seat, started))
        })?;
        let state = self.snapshot()?;
        self.ctx.send_json(
            conn,
            &json!({
                "kind": "welcome",
                "seat": seat,
                "role": if seat.is_some() { "player" } else { "observer" },
                "state": state,
            }),
        )?;
        if started {
            self.ctx
                .broadcast("game", &json!({"kind":"started","state":state}))?;
            self.queue_listing("active", &state["expires_at"]);
        }
        Ok(())
    }

    fn error(&self, conn: &str, code: &str, state: Option<Value>) -> Result<()> {
        let mut frame = json!({"kind":"error","code":code});
        if let Some(state) = state {
            frame["state"] = state;
        }
        self.ctx.send_json(conn, &frame)
    }

    fn message(&self, conn: &str, event: &Value) -> Result<()> {
        #[derive(Deserialize)]
        struct Command {
            kind: String,
            pit: i64,
            revision: i64,
        }
        let frame = event["payload"]
            .as_str()
            .and_then(|s| serde_json::from_str::<Command>(s).ok());
        let Some(frame) = frame.filter(|f| f.kind == "move" && event["binary"] != true) else {
            return self.error(conn, "invalid_message", None);
        };
        self.expire_if_due(false)?;
        let rows = self.ctx.db().query(
            "SELECT status, turn, revision, board,
                    (SELECT seat FROM connections WHERE connection_id=?) AS seat
             FROM game",
            &[json!(conn)],
        )?;
        let Some(row) = rows.first() else {
            return self.error(conn, "game_not_found", None);
        };
        if row["status"] == "expired" {
            return self.error(conn, "game_expired", Some(self.snapshot()?));
        }
        let Some(seat) = row["seat"].as_u64() else {
            return self.error(conn, "observer_cannot_move", None);
        };
        let mut board = read_board(row)?;
        let outcome = if row["status"] != "active" {
            Err("game_not_active")
        } else if row["revision"] != frame.revision {
            Err("stale_revision")
        } else if row["turn"] != seat {
            Err("not_your_turn")
        } else {
            board.play(seat as usize, frame.pit)
        };
        let moved = match outcome {
            Ok(moved) => moved,
            Err(code) => return self.error(conn, code, Some(self.snapshot()?)),
        };
        let finished = moved.winner.is_some();
        let turn = (!finished).then_some(if moved.extra_turn { seat } else { 1 - seat });
        self.ctx.db().execute(
            "UPDATE game SET board=?, status=?, turn=?, winner=?, revision=revision+1",
            &[
                json!(json!(board).to_string()),
                json!(if finished { "finished" } else { "active" }),
                json!(turn),
                json!(moved.winner),
            ],
        )?;
        let state = self.snapshot()?;
        let mut frame = json!(moved);
        frame["kind"] = json!("moved");
        frame["state"] = state;
        self.ctx.broadcast("game", &frame)?;
        if finished {
            self.queue_listing("finished", &frame["state"]["expires_at"]);
        }
        Ok(())
    }
}

fn read_board(row: &Value) -> Result<Board> {
    serde_json::from_str(row["board"].as_str().unwrap_or(""))
        .map_err(|e| Error::domain(e.to_string()))
}

pub async fn handle(ctx: Context, event: Value) -> Result<Value> {
    let game = Game {
        ctx: &ctx,
        id: event["atom"]["id"]
            .as_str()
            .ok_or_else(|| Error::domain("Missing game identity"))?,
    };
    let conn = event["conn"]["id"].as_str().unwrap_or("");
    match event["kind"].as_str() {
        Some("invoke") => match event["method"].as_str() {
            Some("create") => return game.create(&event["args"][0], &event["args"][1]),
            Some("snapshot") => {
                game.expire_if_due(false)?;
                return game.snapshot();
            }
            _ => return Err(Error::new("method_not_found", "Unknown game method")),
        },
        Some("ws.connect") => game.connect(conn, &event["params"])?,
        Some("ws.message") => game.message(conn, &event)?,
        Some("ws.close") => {
            ctx.db().execute(
                "DELETE FROM connections WHERE connection_id=?",
                &[json!(conn)],
            )?;
        }
        Some("timer") if event["name"] == EXPIRY => game.expire_if_due(true)?,
        _ => {}
    }
    Ok(Value::Null)
}

atoms_guest::export_atom!(handle, "../atom.json");
