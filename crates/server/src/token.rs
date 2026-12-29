//! Access tokens for agents. A token opens `/mcp`, and nothing else opens it.

use std::{collections::HashMap, sync::Arc, time::Instant};

use axum::{
    Json,
    extract::{
        Path, Request, State,
        rejection::{JsonRejection, PathRejection},
    },
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tracing::info;

use crate::{
    auth::{RateLimit, hash_token, lock, new_token},
    http::{ApiError, App},
    id::Id,
    time::unix_now,
};

/// Lets people and programs that look for leaked secrets recognize one.
const PREFIX: &str = "piggy_";
/// In characters.
const MAX_NAME: usize = 50;
const MAX_TOKENS: i64 = 50;
/// How far behind `last_used_at` can be, in seconds, so that not every request writes to the disk.
const LAST_USED_STEP: i64 = 5 * 60;
/// Far more than an agent needs, and few enough to stop one that runs wild.
const REQUESTS_PER_MINUTE: u32 = 120;

/// By token.
pub type Limits = HashMap<Id, RateLimit>;

/// What the user sees of a token.
#[derive(Serialize)]
pub struct Token {
    id: Id,
    name: String,
    created_at: i64,
    last_used_at: Option<i64>,
}

#[derive(Deserialize)]
pub struct Create {
    name: String,
}

/// The only time that the token itself leaves the server.
#[derive(Serialize)]
pub struct Created {
    #[serde(flatten)]
    token: Token,
    secret: String,
}

/// The agent that a request comes from.
#[derive(Clone)]
pub struct Agent {
    pub token: Id,
    pub name: String,
}

/// `GET /api/tokens`
pub async fn list(State(app): State<Arc<App>>) -> Result<Json<Vec<Token>>, ApiError> {
    let tokens = app
        .db
        .call(|conn| {
            conn.prepare("SELECT id, name, created_at, last_used_at FROM token ORDER BY id")?
                .query_map((), |row| {
                    Ok(Token {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        created_at: row.get(2)?,
                        last_used_at: row.get(3)?,
                    })
                })?
                .collect()
        })
        .await?;
    Ok(Json(tokens))
}

/// `POST /api/tokens`
pub async fn create(
    State(app): State<Arc<App>>,
    body: Result<Json<Create>, JsonRejection>,
) -> Result<Json<Created>, ApiError> {
    let name = body?.0.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.contains(char::is_control) {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("Give the token a name with at most {MAX_NAME} characters."),
        ));
    }
    let secret = format!("{PREFIX}{}", new_token()?);
    let token_hash = hash_token(&secret);
    let token = Token {
        id: Id::new(),
        name,
        created_at: unix_now(),
        last_used_at: None,
    };
    let (id, name, created_at) = (token.id, token.name.clone(), token.created_at);
    let created = app
        .db
        .call(move |conn| {
            conn.execute(
                "INSERT INTO token (id, name, token_hash, created_at) SELECT ?1, ?2, ?3, ?4
                 WHERE (SELECT count(*) FROM token) < ?5 ON CONFLICT (name) DO NOTHING",
                (id, name, token_hash, created_at, MAX_TOKENS),
            )
        })
        .await?;
    if created == 0 {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "There is a token with this name already, or there are too many. Choose another name, or revoke a token.",
        ));
    }
    info!("created an access token");
    Ok(Json(Created { token, secret }))
}

/// `DELETE /api/tokens/{id}`: from now on, no request with the token gets through.
pub async fn revoke(
    State(app): State<Arc<App>>,
    id: Result<Path<Id>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    let Path(id) = id?;
    app.db
        .call(move |conn| conn.execute("DELETE FROM token WHERE id = ?1", [id]))
        .await?;
    lock(&app.agent_limits).remove(&id);
    info!("revoked an access token");
    Ok(StatusCode::NO_CONTENT)
}

/// Lets only requests with a token through, and tells the handler which [`Agent`] it is.
pub async fn require_token(
    State(app): State<Arc<App>>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let Some(token_hash) = bearer(request.headers()).map(hash_token) else {
        return Ok(unauthorized());
    };
    let agent = app
        .db
        .call(move |conn| find(conn, token_hash, unix_now()))
        .await?;
    let Some(agent) = agent else {
        return Ok(unauthorized());
    };
    let attempt = lock(&app.agent_limits)
        .entry(agent.token)
        .or_default()
        .attempt(Instant::now(), REQUESTS_PER_MINUTE);
    attempt.map_err(|wait| ApiError::too_many_attempts(wait.as_secs() + 1))?;
    request.extensions_mut().insert(agent);
    Ok(next.run(request).await)
}

/// `None` if the token was revoked.
pub fn name(conn: &Connection, id: Id) -> rusqlite::Result<Option<String>> {
    let sql = "SELECT name FROM token WHERE id = ?1";
    conn.query_row(sql, [id], |row| row.get(0)).optional()
}

fn find(conn: &Connection, token_hash: [u8; 32], now: i64) -> rusqlite::Result<Option<Agent>> {
    let sql = "SELECT id, name, last_used_at FROM token WHERE token_hash = ?1";
    let found = conn
        .query_row(sql, [token_hash], |row| {
            let agent = Agent {
                token: row.get(0)?,
                name: row.get(1)?,
            };
            Ok((agent, row.get::<_, Option<i64>>(2)?))
        })
        .optional()?;
    let Some((agent, last_used_at)) = found else {
        return Ok(None);
    };
    // Also if the clock was ahead once.
    if last_used_at.is_none_or(|last| !(last..last + LAST_USED_STEP).contains(&now)) {
        let sql = "UPDATE token SET last_used_at = ?2 WHERE id = ?1";
        conn.execute(sql, (agent.token, now))?;
    }
    Ok(Some(agent))
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then_some(token.trim())
}

fn unauthorized() -> Response {
    let mut response = ApiError::new(
        StatusCode::UNAUTHORIZED,
        "This needs an access token of Piggy, as `Authorization: Bearer <token>`. The user creates one in the settings of Piggy.",
    )
    .into_response();
    response
        .headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    response
}
