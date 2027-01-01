//! The browsers that want notifications. Each one belongs to its session.

use std::sync::Arc;

use axum::{
    Extension, Json,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
};
use rusqlite::{Connection, OptionalExtension, Row, types::Type};
use serde::{Deserialize, Serialize};
use url::Url;

use super::web_push::{Identity, Target};
use crate::{
    auth::{Session, signed_out},
    http::{ApiError, App},
    time::unix_now,
};

/// In bytes, for the request that turns them on.
pub const MAX_SUBSCRIPTION: usize = 8 * 1024;
/// Far more than one person has.
const MAX_BROWSERS: u32 = 10;

#[derive(Serialize)]
pub struct Status {
    /// Who may send messages to the browser, as it wants to know it.
    key: String,
    /// What the server knows about this browser. Another address, or none, means that it has to turn them on again.
    endpoint: Option<String>,
}

/// What browsers make of a `PushSubscription`.
#[derive(Deserialize)]
pub struct Subscription {
    endpoint: String,
    keys: Keys,
}

#[derive(Deserialize)]
struct Keys {
    p256dh: String,
    auth: String,
}

/// `GET /api/notifications`
pub async fn status(
    State(app): State<Arc<App>>,
    Extension(session): Extension<Session>,
) -> Result<Json<Status>, ApiError> {
    let read = move |conn: &mut Connection| {
        let sql = "SELECT endpoint FROM subscription WHERE token_hash = ?1";
        let endpoint = conn.query_row(sql, [session.token_hash], |row| row.get(0));
        Ok((endpoint.optional()?, identity(conn)?))
    };
    let (endpoint, key) = app.db.call(read).await?;
    let key = match key {
        Some(key) => key,
        None => create_identity(&app).await?,
    };
    let key = Identity::read(&key)?.public_key();
    Ok(Json(Status { key, endpoint }))
}

/// `PUT /api/notifications`: turns them on for this browser, or notes its new address.
pub async fn turn_on(
    State(app): State<Arc<App>>,
    Extension(session): Extension<Session>,
    body: Result<Json<Subscription>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    let Json(Subscription { endpoint, keys }) = body?;
    let target = Target::parse(&endpoint, &keys.p256dh, &keys.auth).ok_or_else(|| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Piggy cannot send notifications to this browser.",
        )
    })?;
    let store = move |conn: &mut Connection| {
        let transaction = conn.transaction()?;
        let is_first = !exist(&transaction)?;
        let is_stored = store(&transaction, &session, &target)?;
        if is_first {
            // They are on the page already. Only what comes after this is news.
            super::note_all(&transaction)?;
        }
        transaction.commit()?;
        Ok(is_stored)
    };
    match app.db.call(store).await? {
        true => Ok(StatusCode::NO_CONTENT),
        false => Err(signed_out()),
    }
}

/// `DELETE /api/notifications`
pub async fn turn_off(
    State(app): State<Arc<App>>,
    Extension(session): Extension<Session>,
) -> Result<StatusCode, ApiError> {
    let sql = "DELETE FROM subscription WHERE token_hash = ?1";
    let forget = move |conn: &mut Connection| conn.execute(sql, [session.token_hash]);
    app.db.call(forget).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Returns `false` if the session has ended in the meantime.
fn store(conn: &Connection, session: &Session, target: &Target) -> rusqlite::Result<bool> {
    // The address can be the one of an older session of this browser, which this replaces.
    let stored = conn.execute(
        "INSERT OR REPLACE INTO subscription (token_hash, endpoint, p256dh, auth)
         SELECT token_hash, ?2, ?3, ?4 FROM session WHERE token_hash = ?1",
        (
            session.token_hash,
            target.endpoint.as_str(),
            &target.p256dh,
            &target.auth,
        ),
    )?;
    // The others are those that nobody has used for the longest time. They come back when somebody does.
    conn.execute(
        "DELETE FROM subscription WHERE token_hash NOT IN
            (SELECT token_hash FROM subscription JOIN session USING (token_hash)
             ORDER BY token_hash = ?1 DESC, expires_at DESC LIMIT ?2)",
        (session.token_hash, MAX_BROWSERS),
    )?;
    Ok(stored > 0)
}

/// Whether any browser wants notifications. Forgets those whose session is over.
pub fn exist(conn: &Connection) -> rusqlite::Result<bool> {
    conn.execute(
        "DELETE FROM subscription WHERE token_hash NOT IN
            (SELECT token_hash FROM session WHERE expires_at > ?1)",
        [unix_now()],
    )?;
    conn.query_row("SELECT EXISTS (SELECT 1 FROM subscription)", (), |row| {
        row.get(0)
    })
}

pub fn all(conn: &Connection) -> rusqlite::Result<Vec<Target>> {
    conn.prepare("SELECT endpoint, p256dh, auth FROM subscription")?
        .query_map((), from_row)?
        .collect()
}

fn from_row(row: &Row) -> rusqlite::Result<Target> {
    let endpoint: String = row.get(0)?;
    let invalid = |error| rusqlite::Error::FromSqlConversionFailure(0, Type::Text, error);
    Ok(Target {
        endpoint: Url::parse(&endpoint).map_err(|error| invalid(error.into()))?,
        p256dh: row.get(1)?,
        auth: row.get(2)?,
    })
}

/// The browser does not want them any more.
pub fn forget(conn: &Connection, endpoint: &Url) -> rusqlite::Result<()> {
    let sql = "DELETE FROM subscription WHERE endpoint = ?1";
    conn.execute(sql, [endpoint.as_str()]).map(drop)
}

/// See [`Identity::read`].
pub fn identity(conn: &Connection) -> rusqlite::Result<Option<Vec<u8>>> {
    conn.query_row("SELECT pkcs8 FROM push_key", (), |row| row.get(0))
        .optional()
}

/// Returns the one that is stored, which another browser can have needed first.
async fn create_identity(app: &App) -> anyhow::Result<Vec<u8>> {
    let new = Identity::generate()?;
    let store = move |conn: &mut Connection| {
        conn.query_row(
            "INSERT INTO push_key (id, pkcs8) VALUES (1, ?1)
             ON CONFLICT DO UPDATE SET pkcs8 = pkcs8 RETURNING pkcs8",
            [new],
            |row| row.get(0),
        )
    };
    app.db.call(store).await
}
