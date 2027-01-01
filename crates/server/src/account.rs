//! The accounts that Piggy publishes to by itself. Each one is a channel. Their logins stay on the server.

use std::sync::Arc;

use axum::{
    Json,
    extract::{
        Path, State,
        rejection::{JsonRejection, PathRejection},
    },
    http::StatusCode,
};
use piggy_rules::Service;
use rusqlite::{Connection, OptionalExtension, Row};
use serde::Serialize;

use crate::{
    channel::{self, Channel},
    db,
    http::{ApiError, App},
    id::Id,
    notify,
    services::{
        Cause, Failure,
        direct::{self, Form, Login, Place, discord, telegram},
    },
    time::unix_now,
};

/// What browsers get to see. The channel says whose account it is, and whether Piggy can publish to it.
#[derive(Serialize)]
pub struct Account {
    channel: Id,
    network: &'static str,
    #[serde(flatten)]
    place: Place,
    checked_at: i64,
    /// Why the last check failed.
    error: Option<String>,
}

const SELECT: &str =
    "SELECT account.*, organization FROM account JOIN channel ON channel.id = channel_id";

fn from_row(row: &Row) -> rusqlite::Result<Account> {
    let login: Login = row.get::<_, db::Json<_>>("login")?.0;
    Ok(Account {
        channel: row.get("channel_id")?,
        network: login.network(),
        place: login.place(row.get("organization")?),
        checked_at: row.get("checked_at")?,
        error: row.get("error")?,
    })
}

pub fn login(conn: &Connection, channel: Id) -> rusqlite::Result<Option<Login>> {
    let sql = "SELECT login FROM account WHERE channel_id = ?1";
    let login = conn.query_row(sql, [channel], |row| Ok(row.get::<_, db::Json<_>>(0)?.0));
    login.optional()
}

/// Stores what a network has changed in a login, unless the user has entered another one in the meantime.
pub fn renew(conn: &Connection, channel: Id, now: Login) -> rusqlite::Result<()> {
    if login(conn, channel)?.as_ref() == Some(&now) {
        let sql = "UPDATE account SET login = ?2 WHERE channel_id = ?1";
        conn.execute(sql, (channel, db::Json(now)))?;
    }
    Ok(())
}

/// Notes that the network does not accept the login any more. `reason` says what to do.
pub fn has_no_access(conn: &Connection, id: Id, reason: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE account SET error = ?2 WHERE channel_id = ?1",
        (id, reason),
    )?;
    channel::update(conn, id, |channel| {
        channel.state = channel::State::Reconnect;
        channel.note = Some(reason.to_owned());
    })
}

/// `GET /api/accounts`
pub async fn list(State(app): State<Arc<App>>) -> Result<Json<Vec<Account>>, ApiError> {
    let read = |conn: &mut Connection| {
        let sql = format!("{SELECT} ORDER BY channel.rowid");
        conn.prepare(&sql)?.query_map((), from_row)?.collect()
    };
    Ok(Json(app.db.call(read).await?))
}

async fn answer(app: &App, id: Id) -> Result<Json<Account>, ApiError> {
    let read = move |conn: &mut Connection| {
        let sql = format!("{SELECT} WHERE channel_id = ?1");
        conn.query_row(&sql, [id], from_row).optional()
    };
    app.db.call(read).await?.map(Json).ok_or_else(not_connected)
}

fn not_connected() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "This account is not connected.")
}

/// `POST /api/accounts`: stores the login if it works. An account that is there already gets it too, and stays
/// the same channel.
pub async fn connect(
    State(app): State<Arc<App>>,
    form: Result<Json<Form>, JsonRejection>,
) -> Result<Json<Account>, ApiError> {
    let Json(form) = form?;
    log_in(&app, form, None).await
}

/// `PUT /api/accounts/{channel id}`: replaces the login of an account. One of another account changes nothing: posts
/// could be waiting for that one, and would go out. The same is true for one that was removed in the meantime.
pub async fn replace(
    State(app): State<Arc<App>>,
    id: Result<Path<Id>, PathRejection>,
    form: Result<Json<Form>, JsonRejection>,
) -> Result<Json<Account>, ApiError> {
    let (Path(id), Json(form)) = (id?, form?);
    log_in(&app, form, Some(id)).await
}

/// `expected` is the only account that it can be for.
async fn log_in(app: &App, form: Form, expected: Option<Id>) -> Result<Json<Account>, ApiError> {
    let refused = |message| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, message);
    let read = |conn: &mut Connection| {
        let known = channel::of_service(conn, Service::Direct)?.into_iter();
        let known = known.map(|stored| Ok((login(conn, stored.id())?, stored)));
        known.collect::<rusqlite::Result<Vec<_>>>()
    };
    let known = app.db.call(read).await?;
    let connected = direct::connect(&app.services, form, &known).await;
    let (login, stored) = connected.map_err(|failure| refused(failure.message))?;
    let id = stored.id();
    if expected.is_some_and(|expected| expected != id) {
        let Channel { name, handle, .. } = stored.channel;
        let whose = match handle {
            Some(handle) => format!("{name} (@{handle})"),
            None => name,
        };
        return Err(refused(format!(
            "This belongs to another account, {whose}. Nothing was changed."
        )));
    }
    let write = move |conn: &Connection| {
        if expected.is_some() && self::login(conn, id)?.is_none() {
            return Ok(false);
        }
        channel::store(conn, stored)?;
        conn.execute(
            "INSERT OR REPLACE INTO account (channel_id, login, checked_at) VALUES (?1, ?2, ?3)",
            (id, db::Json(login), unix_now()),
        )?;
        Ok(true)
    };
    if !app.write(write).await? {
        return Err(not_connected());
    }
    app.publisher.wake();
    answer(app, id).await
}

/// `POST /api/accounts/telegram/chats`: the chats that the user can choose for a bot.
pub async fn find_chats(
    State(app): State<Arc<App>>,
    search: Result<Json<telegram::Search>, JsonRejection>,
) -> Result<Json<telegram::Chats>, ApiError> {
    let Json(search) = search?;
    let found = telegram::find_chats(&app.services, &search).await;
    let refused =
        |failure: Failure| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, failure.message);
    found.map(Json).map_err(refused)
}

/// `POST /api/accounts/discord/channels`: the channels that the user can choose for a bot.
pub async fn find_channels(
    State(app): State<Arc<App>>,
    search: Result<Json<discord::Search>, JsonRejection>,
) -> Result<Json<discord::Channels>, ApiError> {
    let Json(search) = search?;
    let found = discord::find_channels(&app.services, &search).await;
    let refused =
        |failure: Failure| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, failure.message);
    found.map(Json).map_err(refused)
}

/// `POST /api/accounts/{channel id}/refresh`: loads the name and the limits again.
pub async fn refresh(
    State(app): State<Arc<App>>,
    id: Result<Path<Id>, PathRejection>,
) -> Result<Json<Account>, ApiError> {
    let Path(id) = id?;
    let read = move |conn: &mut Connection| Ok(login(conn, id)?.zip(channel::read(conn, id)?));
    let (login, stored) = app.db.call(read).await?.ok_or_else(not_connected)?;
    let channel = login.clone().client(&app.services).channel(&stored).await;
    app.write(move |conn| {
        // The user can connect it again in the meantime.
        if self::login(conn, id)? != Some(login) {
            return Ok(());
        }
        let error = channel.as_ref().err().map(|failure| &failure.message);
        conn.execute(
            "UPDATE account SET checked_at = ?2, error = ?3 WHERE channel_id = ?1",
            (id, unix_now(), error),
        )?;
        match channel {
            Ok(stored) => channel::store(conn, stored),
            Err(failure) if failure.cause == Cause::Unauthorized => {
                has_no_access(conn, id, &failure.message)?;
                notify::note_login(conn, id)
            }
            Err(_) => Ok(()),
        }
    })
    .await?;
    answer(&app, id).await
}

/// `DELETE /api/accounts/{channel id}`: forgets the login. What was waiting for its time stays here.
pub async fn disconnect(
    State(app): State<Arc<App>>,
    id: Result<Path<Id>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    let Path(id) = id?;
    app.write(move |conn| {
        let deleted = conn.execute("DELETE FROM account WHERE channel_id = ?1", [id])?;
        if deleted == 0 {
            return Ok(());
        }
        channel::update(conn, id, |channel| {
            channel.state = channel::State::Gone;
            channel.note = None;
        })
    })
    .await?;
    app.publisher.wake();
    Ok(StatusCode::NO_CONTENT)
}
