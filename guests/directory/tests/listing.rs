use atoms_guest::{Context, Value, json};
use atoms_harness::Harness;

fn invoke(ctx: &Context, method: &str, args: Value) -> Value {
    futures_executor::block_on(mancala_directory::handle(
        ctx.clone(),
        json!({"kind":"invoke", "method":method, "args":args}),
    ))
    .unwrap()
}

#[test]
fn retried_registration_and_late_jobs_preserve_game_progress() {
    let harness = Harness::new(&[include_str!("../migrations/001_games.sql")], |_| {
        panic!("A directory turn only needs SQLite")
    })
    .unwrap();
    let ctx = harness.context("GameDirectory", "lobby");
    let registration = json!(["one", "2099-01-01T00:00:00+00:00"]);
    let active = json!(["one", "active", null]);

    invoke(&ctx, "register", registration.clone());
    invoke(&ctx, "updateStatus", active.clone());
    invoke(&ctx, "register", registration);
    assert_eq!(invoke(&ctx, "randomActive", json!([5])), json!(["one"]));

    invoke(&ctx, "updateStatus", json!(["one", "finished", null]));
    invoke(&ctx, "updateStatus", active);
    assert_eq!(invoke(&ctx, "randomActive", json!([5])), json!([]));
}
