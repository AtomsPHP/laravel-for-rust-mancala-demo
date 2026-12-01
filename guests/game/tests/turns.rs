// Native guest turns with real SQLite. The fake timer records scheduling but
// never fires, so a read or handshake must independently enforce the deadline.
use atoms_guest::{Result, Value, json};
use atoms_harness::Harness;
use std::{cell::RefCell, rc::Rc};

struct Table {
    harness: Rc<Harness>,
    operations: Rc<RefCell<Vec<Value>>>,
}

impl Table {
    fn new(expiry: &str) -> Self {
        let operations = Rc::new(RefCell::new(Vec::new()));
        let calls = operations.clone();
        let harness = Harness::new(
            &[include_str!("../migrations/001_game.sql")],
            move |message| {
                calls.borrow_mut().push(message);
                Ok(json!({"ok":true}))
            },
        )
        .unwrap();
        let table = Self {
            harness,
            operations,
        };
        table
            .turn(json!({"kind":"invoke","method":"create","args":["creator",expiry]}))
            .unwrap();
        table
    }

    fn turn(&self, mut event: Value) -> Result<Value> {
        event["atom"] = json!({"type":"MancalaGame","id":"one"});
        futures_executor::block_on(mancala_game::handle(
            self.harness.context("MancalaGame", "one"),
            event,
        ))
    }
    fn connect(&self, id: &str, key: &str) {
        self.turn(json!({"kind":"ws.connect","conn":{"id":id},"params":{"client_id":key}}))
            .unwrap();
    }
    fn message(&self, id: &str, body: Value) -> Value {
        self.turn(json!({"kind":"ws.message","conn":{"id":id},"payload":body.to_string()}))
            .unwrap();
        let ops = self.operations.borrow();
        let op = ops.last().unwrap();
        serde_json::from_str(
            op["payload"]
                .as_str()
                .or_else(|| op["frame"].as_str())
                .unwrap(),
        )
        .unwrap()
    }
    fn snapshot(&self) -> Value {
        self.turn(json!({"kind":"invoke","method":"snapshot","args":[]}))
            .unwrap()
    }
}

#[test]
fn read_and_connect_enforce_the_deadline_before_the_alarm() {
    for read_first in [false, true] {
        let table = Table::new("2000-01-01T00:00:00+00:00");
        if read_first {
            assert_eq!(table.snapshot()["status"], "expired");
        }
        table.connect("socket", "creator");
        let last = table.operations.borrow().last().unwrap().clone();
        assert_eq!(last["code"], 4408);
        assert_eq!(last["op"], "ws.close");
        let state = table.snapshot();
        assert_eq!(state["players"], 0);
        assert_eq!(state["pits"], json!([]));
        assert_eq!(state["turn"], Value::Null);
        table
            .turn(json!({"kind":"timer","name":"expire-game"}))
            .unwrap();
        assert_eq!(
            table.harness.jobs().len(),
            1,
            "expire only once, even on a later timer"
        );
    }
}

#[test]
fn moves_after_the_deadline_report_expiry_even_after_the_seat_is_released() {
    let table = Table::new("2099-01-01T00:00:00+00:00");
    table.connect("a", "creator");
    table.connect("b", "other");
    table
        .harness
        .context("MancalaGame", "one")
        .db()
        .execute(
            "UPDATE game SET expires_at='2000-01-01T00:00:00+00:00'",
            &[],
        )
        .unwrap();

    let command = json!({"kind":"move", "pit":2, "revision":0});
    for conn in ["a", "b"] {
        let frame = table.message(conn, command.clone());
        assert_eq!(frame["code"], "game_expired");
        assert_eq!(frame["state"]["status"], "expired");
        assert_eq!(frame["state"]["revision"], 0);
        assert_eq!(frame["state"]["players"], 0);
    }
}

#[test]
fn invalid_and_stale_moves_do_not_write_or_broadcast() {
    let table = Table::new("2099-01-01T00:00:00+00:00");
    table.connect("a", "creator");
    let play = |pit, revision| json!({"kind":"move","pit":pit,"revision":revision});
    assert_eq!(table.message("a", play(2, 0))["code"], "game_not_active");
    table.connect("b", "other");
    table.connect("c", "third");
    assert_eq!(
        table.message("a", json!({"pit":"2"}))["code"],
        "invalid_message"
    );
    assert_eq!(
        table.message("c", play(2, 0))["code"],
        "observer_cannot_move"
    );
    assert_eq!(table.message("b", play(6, 0))["code"], "not_your_turn");
    assert_eq!(table.message("a", play(6, 0))["code"], "pit_not_owned");
    assert_eq!(
        table.message("a", play(2, 0))["payload"]["state"]["revision"],
        1
    );
    let current = table.snapshot();
    let stale = table.message("a", play(2, 0));
    assert_eq!(stale["code"], "stale_revision");
    assert_eq!(stale["state"], current);
    assert_eq!(table.message("a", play(2, 1))["code"], "pit_empty");
    assert_eq!(current, table.snapshot());
}

#[test]
fn finishing_a_game_queues_the_final_status_and_refuses_further_moves() {
    let table = Table::new("2099-01-01T00:00:00+00:00");
    table.connect("a", "creator");
    table.connect("b", "other");
    let mut state = table.snapshot();
    for revision in 0..300 {
        let seat = state["turn"].as_u64().unwrap() as usize;
        let pit = (seat * 6..seat * 6 + 6)
            .find(|&pit| state["pits"][pit].as_u64().unwrap() > 0)
            .unwrap();
        let conn = ["a", "b"][seat];
        let moved = table.message(conn, json!({"kind":"move", "pit":pit, "revision":revision}));
        state = moved["payload"]["state"].clone();
        assert_eq!(state["revision"], revision + 1);
        if state["status"] == "finished" {
            assert_eq!(state["turn"], Value::Null);
            assert_eq!(state["pits"], json!(vec![0; 12]));
            let first = state["stores"][0].as_i64().unwrap();
            let second = state["stores"][1].as_i64().unwrap();
            assert_eq!(first + second, 48);
            let winner = if first > second {
                0
            } else if first < second {
                1
            } else {
                -1
            };
            assert_eq!(state["winner"], winner);
            let jobs = table.harness.jobs();
            let statuses: Vec<_> = jobs
                .iter()
                .map(|job| {
                    let body: Value = serde_json::from_str(job["body"].as_str().unwrap()).unwrap();
                    assert_eq!(body["job"], "UpdateGameListing");
                    body["args"]["status"].clone()
                })
                .collect();
            assert_eq!(statuses, vec![json!("active"), json!("finished")]);
            assert_eq!(
                table.message(conn, json!({"kind":"move","pit":pit,"revision":revision+1}))["code"],
                "game_not_active"
            );
            return;
        }
    }
    panic!("Expected a finished game");
}

#[test]
fn a_failed_listing_dispatch_leaves_both_players_in_the_active_game() {
    use atoms_guest::{Context, Error, Host, Operation};

    struct Unavailable(Rc<Harness>);
    impl Host for Unavailable {
        fn sync(&self, msg: Value) -> Result<Value> {
            if msg["op"] == "dispatch.enqueue" {
                Err(Error::domain("Callback unavailable"))
            } else {
                self.0.sync(msg)
            }
        }
        fn transaction(&self, f: &mut dyn FnMut() -> Result<()>) -> Result<()> {
            self.0.transaction(f)
        }
        fn request(&self, msg: Value) -> Operation<'_> {
            self.0.request(msg)
        }
    }
    let table = Table::new("2099-01-01T00:00:00+00:00");
    let identity = json!({"type":"MancalaGame","id":"one"});
    let ctx = Context::new(
        Rc::new(Unavailable(table.harness.clone())),
        identity.clone(),
    );
    futures_executor::block_on(mancala_game::handle(
        ctx,
        json!({
            "atom":identity, "kind":"ws.connect", "conn":{"id":"b"}, "params":{"client_id":"other"}
        }),
    ))
    .unwrap();
    let state = table.snapshot();
    assert_eq!(state["status"], "active");
    assert_eq!(state["players"], 2);
}
