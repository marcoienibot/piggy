//! The accounts at Buffer and Postiz. Their keys stay on the server.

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
use rusqlite::{Connection as Database, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::{
    account,
    channel::{self, Stored},
    db::Name,
    http::{ApiError, App},
    id::Id,
    services::{Account, ApiKey, Cause, Failure, Login, Outlet, postiz},
    time::unix_now,
};

/// What browsers get to see.
#[derive(Serialize)]
pub struct Connection {
    account: Option<String>,
    url: Option<String>,
    checked_at: i64,
    /// Why the last check failed.
    error: Option<String>,
    /// How many there are to publish to.
    channels: u32,
}

#[derive(Serialize)]
pub struct Connections {
    buffer: Option<Connection>,
    postiz: Option<Connection>,
}

/// The services with a key. Accounts at a network have their own routes, see `account.rs`.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Remote {
    Buffer,
    Postiz,
}

impl From<Remote> for Service {
    fn from(remote: Remote) -> Self {
        match remote {
            Remote::Buffer => Self::Buffer,
            Remote::Postiz => Self::Postiz,
        }
    }
}

#[derive(Deserialize)]
pub struct Connect {
    api_key: ApiKey,
    /// Of Postiz.
    #[serde(default)]
    url: String,
}

#[derive(Deserialize)]
pub struct Lookup {
    tool: String,
    data: Map<String, Value>,
}

#[derive(Serialize)]
pub struct Found {
    output: Value,
}

pub fn login(conn: &Database, outlet: Outlet) -> rusqlite::Result<Option<Login>> {
    let service = match outlet {
        Outlet::Service(service) => service,
        Outlet::Direct { channel, .. } => {
            return Ok(account::login(conn, channel)?.map(Login::Direct));
        }
    };
    let sql = "SELECT api_key, url FROM connection WHERE service = ?1";
    let login = conn.query_row(sql, [Name(service)], |row| {
        let key = row.get(0)?;
        let url: Option<String> = row.get(1)?;
        let url = url.and_then(|url| Url::parse(&url).ok());
        Ok(match (service, url) {
            (Service::Buffer, _) => Some(Login::Buffer { key }),
            (Service::Postiz, url) => url.map(|url| Login::Postiz { key, url }),
            (Service::Direct, _) => None,
        })
    });
    Ok(login.optional()?.flatten())
}

/// When the channels were loaded. `None` if the last try failed.
pub fn checked_at(conn: &Database, service: Service) -> rusqlite::Result<Option<i64>> {
    let sql = "SELECT checked_at FROM connection WHERE service = ?1 AND error IS NULL";
    conn.query_row(sql, [Name(service)], |row| row.get(0))
        .optional()
}

/// Notes that the key does not work any more.
pub fn set_error(conn: &Database, service: Service, error: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE connection SET error = ?2 WHERE service = ?1",
        (Name(service), error),
    )?;
    Ok(())
}

async fn read(app: &App, service: Service) -> anyhow::Result<Option<Connection>> {
    let sql = "SELECT account, url, checked_at, error,
                   (SELECT count(*) FROM channel WHERE service = ?1 AND data ->> 'state' != 'gone')
               FROM connection WHERE service = ?1";
    let read = move |conn: &mut Database| {
        let connection = conn.query_row(sql, [Name(service)], |row| {
            Ok(Connection {
                account: row.get(0)?,
                url: row.get(1)?,
                checked_at: row.get(2)?,
                error: row.get(3)?,
                channels: row.get(4)?,
            })
        });
        connection.optional()
    };
    app.db.call(read).await
}

/// `GET /api/connections`
pub async fn list(State(app): State<Arc<App>>) -> Result<Json<Connections>, ApiError> {
    Ok(Json(Connections {
        buffer: read(&app, Service::Buffer).await?,
        postiz: read(&app, Service::Postiz).await?,
    }))
}

/// `PUT /api/connections/{service}`: stores the login if it works, and keeps the old one if not.
pub async fn connect(
    State(app): State<Arc<App>>,
    remote: Result<Path<Remote>, PathRejection>,
    body: Result<Json<Connect>, JsonRejection>,
) -> Result<Json<Connection>, ApiError> {
    let Path(remote) = remote?;
    let service = remote.into();
    let Json(Connect { api_key, url }) = body?;
    let key = api_key.trimmed().ok_or_else(no_key)?;
    // The limit of the old account says nothing about the new one.
    app.services.forget(service);
    let mut address = None;
    let login = match remote {
        Remote::Buffer => Login::Buffer { key: key.clone() },
        Remote::Postiz => {
            let url = postiz::find(&app.services, &key, &url).await;
            let url = url.map_err(|failure| does_not_work(service, failure))?;
            address = Some(url.to_string());
            let key = key.clone();
            Login::Postiz { key, url }
        }
    };
    let account = app.services.client(login).account().await;
    let account = account.map_err(|failure| does_not_work(service, failure))?;
    let Account { name, channels } = account;
    app.write(move |conn| {
        conn.execute(
            "INSERT OR REPLACE INTO connection (service, api_key, url, account, checked_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            (Name(service), key, address, name, unix_now()),
        )?;
        channel::replace(conn, service, channels)
    })
    .await?;
    app.publisher.wake();
    answer(&app, service).await
}

fn no_key() -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, "Enter the API key.")
}

fn does_not_work(service: Service, failure: Failure) -> ApiError {
    let message = match failure.cause {
        Cause::Unauthorized => format!("{service} does not accept this API key."),
        _ => failure.message,
    };
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, message)
}

async fn answer(app: &App, service: Service) -> Result<Json<Connection>, ApiError> {
    let connection = read(app, service).await?;
    connection.map(Json).ok_or_else(|| not_connected(service))
}

fn not_connected(service: Service) -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        format!("{service} is not connected."),
    )
}

/// `POST /api/connections/{service}/refresh`: loads the channels again.
pub async fn refresh(
    State(app): State<Arc<App>>,
    service: Result<Path<Remote>, PathRejection>,
) -> Result<Json<Connection>, ApiError> {
    let service = Service::from(service?.0);
    let login = app.db.call(move |conn| login(conn, service.into()));
    let login = login.await?;
    let login = login.ok_or_else(|| not_connected(service))?;
    let account = app.services.client(login.clone()).account().await;
    app.write(move |conn| {
        // The user can connect another account in the meantime.
        if self::login(conn, service.into())? != Some(login) {
            return Ok(());
        }
        let (name, error) = match account {
            Ok(Account { name, channels }) => {
                channel::replace(conn, service, channels)?;
                (name, None)
            }
            Err(failure) => (None, Some(failure.message)),
        };
        conn.execute(
            "UPDATE connection SET account = coalesce(?2, account), checked_at = ?3, error = ?4
             WHERE service = ?1",
            (Name(service), name, unix_now(), error),
        )?;
        Ok(())
    })
    .await?;
    // A channel can be there again.
    app.publisher.wake();
    answer(&app, service).await
}

/// `DELETE /api/connections/{service}`: forgets the key. What the service has already still goes out.
pub async fn disconnect(
    State(app): State<Arc<App>>,
    service: Result<Path<Remote>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    let service = Service::from(service?.0);
    app.write(move |conn| {
        conn.execute("DELETE FROM connection WHERE service = ?1", [Name(service)])?;
        channel::replace(conn, service, Vec::new())
    })
    .await?;
    app.services.forget(service);
    app.publisher.wake();
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/channels/{id}/lookup`: lets Postiz or the network look something up for the settings of a
/// post.
pub async fn look_up(
    State(app): State<Arc<App>>,
    id: Result<Path<Id>, PathRejection>,
    body: Result<Json<Lookup>, JsonRejection>,
) -> Result<Json<Found>, ApiError> {
    let Path(id) = id?;
    let Json(Lookup { tool, data }) = body?;
    let name = tool.clone();
    let (channel, login) = app
        .db
        .call(move |conn| {
            let channel = channel::read(conn, id)?;
            let channel =
                channel.filter(|stored| stored.channel.tools.iter().any(|t| t.name == name));
            let outlet = channel.as_ref().map(Stored::outlet);
            let login = outlet.map(|outlet| login(conn, outlet)).transpose()?;
            Ok((channel, login.flatten()))
        })
        .await?;
    let (Some(channel), Some(login)) = (channel, login) else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "This channel cannot look that up.",
        ));
    };
    let client = app.services.client(login);
    let output = client.look_up(&channel, &tool, &data).await;
    let output =
        output.map_err(|failure| ApiError::new(StatusCode::BAD_GATEWAY, failure.message))?;
    Ok(Json(Found { output }))
}
