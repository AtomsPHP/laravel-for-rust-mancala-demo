mod jobs;
mod throttle;

use atoms_laravel::{AtomsServiceProvider, Client, callbacks::CallbackConfig, commands::CallerEnv};
use axum::{
    extract::{Path, Query},
    http::{HeaderMap, StatusCode},
    response::Html,
};
use laravel::{
    Application,
    config::config,
    container::Inject,
    http::{Json, Request},
    session::Session,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, num::NonZeroU32};
use subtle::ConstantTimeEq;
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

const GAME: &str = "MancalaGame";
const DIRECTORY: &str = "GameDirectory";
const LOBBY: &str = "public-mancala-lobby";

struct Settings {
    lifetime_hours: u32,
    candidates: usize,
    display_limit: usize,
    refresh_ms: u64,
    drop_ms: u64,
    reconnect_ms: u64,
    reconnect_max_ms: u64,
    tickets_per_minute: NonZeroU32,
    ticket_ms: NonZeroU32,
}

fn main() -> std::process::ExitCode {
    CallerEnv::capture();
    Application::configure()
        .with_providers(|providers| {
            providers.add(AtomsServiceProvider);
        })
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_config(|cfg, env| {
            cfg.set(Settings {
                lifetime_hours: env.get("MANCALA_GAME_LIFETIME_HOURS").unwrap_or(24),
                candidates: env.get("MANCALA_DISCOVERY_CANDIDATES").unwrap_or(20),
                display_limit: env.get("MANCALA_DISCOVERY_LIMIT").unwrap_or(5),
                refresh_ms: env.get("MANCALA_LOBBY_REFRESH_MS").unwrap_or(15000),
                drop_ms: env.get("MANCALA_STONE_DROP_MS").unwrap_or(220),
                reconnect_ms: env.get("MANCALA_RECONNECT_MS").unwrap_or(1200),
                reconnect_max_ms: env.get("MANCALA_RECONNECT_MAX_MS").unwrap_or(15000),
                tickets_per_minute: env
                    .get("MANCALA_TICKET_MINTS_PER_MINUTE")
                    .unwrap_or(NonZeroU32::new(30).unwrap()),
                ticket_ms: env
                    .get("MANCALA_TICKET_TTL_MS")
                    .unwrap_or(NonZeroU32::new(60000).unwrap()),
            });
            cfg.section_mut::<CallbackConfig>()
                .job("UpdateGameListing", jobs::UpdateGameListing::from_args);
        })
        .with_routing(|routing, _| {
            routing.health("/up");
            routing.web(|routes| {
                routes.get(
                    "/",
                    |session: Session| async move { page(session, None, false) },
                );
                routes.get(
                    "/games/{id}",
                    |Path(id): Path<String>, Query(q): Query<Mode>, session: Session| async move {
                        validate_id(&id)?;
                        Ok::<_, laravel::Error>(page(session, Some(id), q.observe()))
                    },
                );
                routes.post("/api/games", create);
                routes.post("/api/games/{id}/ticket", ticket);
                routes.get("/api/games/in-progress", lobby);
            });
        })
        .run()
}

#[derive(Deserialize)]
struct Mode {
    observe: Option<String>,
}
impl Mode {
    fn observe(&self) -> bool {
        self.observe.as_deref().is_some_and(observes)
    }
}

fn observes(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "1" | "true" | "on" | "yes"
    )
}

fn validate_id(id: &str) -> laravel::Result<()> {
    if id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(())
    } else {
        Err(laravel::abort(404))
    }
}

fn player(session: &Session) -> String {
    session
        .get::<String>("mancala_player_id")
        .unwrap_or_else(|| {
            let id = Uuid::new_v4().to_string();
            session.put("mancala_player_id", &id);
            id
        })
}

fn page(session: Session, id: Option<String>, observe: bool) -> Html<String> {
    player(&session);
    let cfg = config();
    let s = cfg.section::<Settings>();
    let boot = json!({
        "gameId": id,
        "mode": if observe { "observe" } else { "player" },
        "gameLifetimeHours": s.lifetime_hours,
        "lobbyRefreshMs": s.refresh_ms,
        "stoneDropMs": s.drop_ms,
        "reconnectMs": s.reconnect_ms,
        "reconnectMaxMs": s.reconnect_max_ms,
    });
    Html(
        include_str!("../../resources/views/app.html")
            .replace("{{token}}", &session.token())
            .replace("{{boot}}", &boot.to_string()),
    )
}

// The framework's web middleware also accepts same-origin fetch metadata.
// Both session-authenticated JSON writes require the token from this page.
fn check_token(session: &Session, headers: &HeaderMap) -> laravel::Result<()> {
    let sent = headers
        .get("x-csrf-token")
        .map(|v| v.as_bytes())
        .unwrap_or_default();
    if bool::from(sent.ct_eq(session.token().as_bytes())) {
        Ok(())
    } else {
        Err(laravel::abort(419))
    }
}

async fn create(
    client: Inject<Client>,
    session: Session,
    headers: HeaderMap,
) -> laravel::Result<(StatusCode, Json<Value>)> {
    check_token(&session, &headers)?;
    let id = Uuid::new_v4().simple().to_string();
    let cfg = config();
    let hours = cfg.section::<Settings>().lifetime_hours;
    let deadline = (OffsetDateTime::now_utc() + Duration::hours(hours.into()))
        .replace_nanosecond(0)?
        .format(&Rfc3339)?
        .replace('Z', "+00:00");
    let state: Value = client
        .call(GAME, &id, "create", json!([player(&session), deadline]))
        .await?;
    client
        .call::<()>(DIRECTORY, LOBBY, "register", json!([id, deadline]))
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(
            json!({"id":id,"url":format!("{}/games/{id}",cfg.app.url),"expires_at":deadline,"state":state}),
        ),
    ))
}

async fn ticket(
    client: Inject<Client>,
    Path(id): Path<String>,
    Query(mode): Query<Mode>,
    session: Session,
    headers: HeaderMap,
    mut request: Request,
) -> laravel::Result<(StatusCode, HeaderMap, Json<Value>)> {
    validate_id(&id)?;
    check_token(&session, &headers)?;
    let cfg = config();
    let settings = cfg.section::<Settings>();
    let (allowed, headers) =
        throttle::claim(session.id(), settings.tickets_per_minute.get()).await?;
    if !allowed {
        return Ok((
            StatusCode::TOO_MANY_REQUESTS,
            headers,
            Json(json!({"message":"Too many requests."})),
        ));
    }
    request.load_input().await?;
    let input: serde_json::Map<String, Value> = request.parse()?;
    let observe = match input.get("observe") {
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(value)) => value.as_i64() == Some(1),
        Some(Value::String(value)) => observes(value),
        None => mode.observe(),
        _ => false,
    };
    let claims = BTreeMap::from([("client_id".into(), player(&session))]);
    let signed = client
        .keys
        .ticket(GAME, &id, &claims, settings.ticket_ms.get().into())?;
    let url = client.ws_url(
        GAME,
        &id,
        &[
            ("channels", "game"),
            ("mode", if observe { "observe" } else { "player" }),
            ("ticket", &signed.value),
        ],
    )?;
    Ok((StatusCode::OK, headers, Json(json!({"url": url}))))
}

async fn lobby(client: Inject<Client>) -> laravel::Result<Json<Value>> {
    let cfg = config();
    let s = cfg.section::<Settings>();
    let ids: Vec<String> = client
        .call(DIRECTORY, LOBBY, "randomActive", json!([s.candidates]))
        .await?;
    let mut games = vec![];
    for id in ids {
        if games.len() >= s.display_limit {
            break;
        }
        let Ok(state) = client.call::<Value>(GAME, &id, "snapshot", json!([])).await else {
            continue;
        };
        if state["status"] != "active" {
            let status = match state["status"].as_str() {
                Some("waiting") => "waiting",
                Some("finished") => "finished",
                _ => "expired",
            };
            let _ = client
                .call::<()>(DIRECTORY, LOBBY, "updateStatus", json!([id, status, null]))
                .await;
            continue;
        }
        games.push(json!({
            "id": id,
            "url": format!("{}/games/{id}?observe=1", cfg.app.url),
            "created_at": state["created_at"],
            "expires_at": state["expires_at"],
            "stores": state["stores"],
            "turn": state["turn"],
            "revision": state["revision"],
        }));
    }
    Ok(Json(json!({"games":games})))
}
