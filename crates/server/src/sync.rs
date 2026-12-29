//! How changes travel between the browsers and the server. docs/SYNC.md explains it.

use std::{convert::Infallible, sync::Arc, time::Duration};

use axum::{
    Extension, Json,
    extract::{
        Query, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::HeaderName,
    response::{
        IntoResponse, Sse,
        sse::{Event, KeepAlive},
    },
};
use futures_util::stream;
use rusqlite::{
    Connection, OptionalExtension, ToSql,
    types::{Assign, FromSql, FromSqlError, FromSqlResult, ValueRef},
};
use serde::{
    Deserialize, Serialize,
    de::{
        IntoDeserializer,
        value::{self, StrDeserializer},
    },
};
use serde_json::Value;

use crate::{
    auth::Session,
    cleanup,
    http::{ApiError, App},
    id::Id,
    media,
    post::{self, Segment},
};

const PAGE_SIZE: i64 = 100;
/// Keeps proxies from closing a quiet connection, and shows both ends when the other one is gone.
const KEEP_ALIVE: Duration = Duration::from_secs(30);

/// The kinds of rows that are synced.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Entity {
    Post,
    Media,
}

impl Entity {
    fn name(self) -> &'static str {
        match self {
            Self::Post => "post",
            Self::Media => "media",
        }
    }

    /// What browsers get to see of a row. `None` if it is gone.
    fn read(self, conn: &Connection, id: Id) -> rusqlite::Result<Option<Value>> {
        match self {
            Self::Post => post::read(conn, id).map(to_json),
            Self::Media => media::read(conn, id).map(to_json),
        }
    }
}

fn to_json(data: Option<impl Serialize>) -> Option<Value> {
    data.map(|data| serde_json::to_value(data).expect("rows can be written as JSON"))
}

impl ToSql for Entity {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        self.name().to_sql(to)
    }
}

impl FromSql for Entity {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let name: StrDeserializer<value::Error> = value.as_str()?.into_deserializer();
        Self::deserialize(name).map_err(FromSqlError::other)
    }
}

/// The state of a row, as browsers store it.
#[derive(Debug, PartialEq, Serialize)]
pub struct Row {
    entity: Entity,
    id: Id,
    seq: i64,
    data: Option<Value>,
}

/// A change with an id, so that it is applied once even if it arrives more often.
#[derive(Deserialize)]
pub struct Mutation {
    pub id: Id,
    /// `None` if this version of Piggy does not know such a change.
    #[serde(flatten)]
    pub change: Option<Change>,
}

/// Browsers store these until they are online, so an old version may have written them. Never change
/// what one means: add a new one, or an optional field.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Change {
    /// Creates a post, edits it, or brings a deleted one back.
    SavePost {
        post: Id,
        /// What the edit started from.
        base: Vec<Segment>,
        segments: Vec<Segment>,
        /// Copies that the user is done with.
        #[serde(default)]
        drop_copies: Vec<Id>,
    },
    DeletePost {
        post: Id,
        /// What the user saw.
        segments: Vec<Segment>,
    },
    SaveAltText {
        media: Id,
        /// Gets the copy if the text loses against another change.
        post: Id,
        base: String,
        text: String,
    },
}

impl Change {
    /// Returns what to tell the user, if something was refused or left out. Refuses before it writes.
    fn apply(self, conn: &Connection) -> rusqlite::Result<Option<String>> {
        match self {
            Self::SavePost {
                post,
                base,
                segments,
                drop_copies,
            } => post::save(conn, post, &base, segments, &drop_copies),
            Self::DeletePost { post, segments } => post::delete(conn, post, &segments),
            Self::SaveAltText {
                media,
                post,
                base,
                text,
            } => media::save_alt_text(conn, media, post, &base, &text),
        }
    }

    /// The rows that this may change.
    fn rows(&self) -> Vec<(Entity, Id)> {
        match self {
            Self::SavePost { post, .. } | Self::DeletePost { post, .. } => {
                vec![(Entity::Post, *post)]
            }
            Self::SaveAltText { media, post, .. } => {
                vec![(Entity::Media, *media), (Entity::Post, *post)]
            }
        }
    }
}

#[derive(Serialize)]
pub struct Outcome {
    pub id: Id,
    /// For the user: why the change was refused, or which part was left out.
    pub error: Option<String>,
}

#[derive(Serialize)]
pub struct Applied {
    pub results: Vec<Outcome>,
    /// The state of every row that the changes name.
    pub rows: Vec<Row>,
}

/// Applies changes in order and wakes the browsers. A refused change does not stop the others.
pub async fn apply(app: &App, mutations: Vec<Mutation>) -> anyhow::Result<Applied> {
    let (applied, seq) = app
        .db
        .call(move |conn| {
            let transaction = conn.transaction()?;
            let mut results = Vec::new();
            let mut touched = Vec::new();
            for Mutation { id, change } in mutations {
                for row in change.iter().flat_map(Change::rows) {
                    if !touched.contains(&row) {
                        touched.push(row);
                    }
                }
                let error = apply_once(&transaction, id, change)?;
                results.push(Outcome { id, error });
            }
            let rows = touched
                .into_iter()
                .map(|(entity, id)| read_row(&transaction, entity, id))
                .collect::<rusqlite::Result<_>>()?;
            let seq = latest_seq(&transaction)?;
            transaction.commit()?;
            Ok((Applied { results, rows }, seq))
        })
        .await?;
    app.announce(seq);
    Ok(applied)
}

fn apply_once(
    conn: &Connection,
    id: Id,
    change: Option<Change>,
) -> rusqlite::Result<Option<String>> {
    let answered = conn
        .query_row("SELECT error FROM mutation WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .optional()?;
    if let Some(error) = answered {
        return Ok(error);
    }
    let error = match change {
        Some(change) => change.apply(conn)?,
        None => Some("The server does not know this kind of change. Update Piggy.".into()),
    };
    conn.execute(
        "INSERT INTO mutation (id, seq, error) VALUES (?1, ?2, ?3)",
        (id, latest_seq(conn)?, &error),
    )?;
    Ok(error)
}

/// Gives a row a new seq, so that browsers fetch it. Call this for every row that changes.
pub fn touch(conn: &Connection, entity: Entity, id: Id) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO change (entity, row_id) VALUES (?1, ?2)",
        (entity, id),
    )?;
    Ok(())
}

pub fn latest_seq(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT coalesce(max(seq), 0) FROM change", (), |row| {
        row.get(0)
    })
}

/// The seq is 0 if there never was such a row.
pub fn read_row(conn: &Connection, entity: Entity, id: Id) -> rusqlite::Result<Row> {
    let seq = conn
        .query_row(
            "SELECT seq FROM change WHERE entity = ?1 AND row_id = ?2",
            (entity, id),
            |row| row.get(0),
        )
        .optional()?;
    Ok(Row {
        entity,
        id,
        seq: seq.unwrap_or(0),
        data: entity.read(conn, id)?,
    })
}

#[derive(Deserialize)]
pub struct Push {
    mutations: Vec<Mutation>,
}

/// `POST /api/sync/push`
pub async fn push(
    State(app): State<Arc<App>>,
    body: Result<Json<Push>, JsonRejection>,
) -> Result<Json<Applied>, ApiError> {
    let Json(Push { mutations }) = body?;
    Ok(Json(apply(&app, mutations).await?))
}

#[derive(Deserialize)]
pub struct PullQuery {
    since: i64,
    /// Nothing is waiting in the outbox of the browser.
    #[serde(default)]
    idle: bool,
}

#[derive(Serialize)]
pub struct Pulled {
    rows: Vec<Row>,
    seq: i64,
}

/// `GET /api/sync/pull`
pub async fn pull(
    State(app): State<Arc<App>>,
    Extension(session): Extension<Session>,
    query: Result<Query<PullQuery>, QueryRejection>,
) -> Result<Json<Pulled>, ApiError> {
    let Query(PullQuery { since, idle }) = query?;
    let pulled = app
        .db
        .call(move |conn| {
            let latest = latest_seq(conn)?;
            // A higher number comes from before a backup was restored, and says nothing about now.
            if idle && since <= latest {
                session.set_synced(conn, since)?;
            }
            let changed: Vec<(Entity, Id)> = conn
                .prepare("SELECT entity, row_id FROM change WHERE seq > ?1 ORDER BY seq LIMIT ?2")?
                .query_map((since, PAGE_SIZE), |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let rows: Vec<Row> = changed
                .into_iter()
                .map(|(entity, id)| read_row(conn, entity, id))
                .collect::<rusqlite::Result<_>>()?;
            let seq = rows.last().map_or(latest, |row| row.seq);
            Ok(Pulled { rows, seq })
        })
        .await?;
    cleanup::run_if_due(&app).await;
    Ok(Json(pulled))
}

/// `GET /api/sync/events`: sends the latest seq now and after every change.
pub async fn events(State(app): State<Arc<App>>) -> impl IntoResponse {
    let mut latest_seq = app.latest_seq.subscribe();
    latest_seq.mark_changed();
    let events = stream::unfold(latest_seq, |mut latest_seq| async {
        latest_seq.changed().await.ok()?;
        let seq = (*latest_seq.borrow_and_update())?;
        let event = Event::default().data(seq.to_string());
        Some((Ok::<_, Infallible>(event), latest_seq))
    });
    // Without this, nginx holds the events back.
    let headers = [(HeaderName::from_static("x-accel-buffering"), "no")];
    let keep_alive = KeepAlive::new().interval(KEEP_ALIVE);
    (headers, Sse::new(events).keep_alive(keep_alive))
}
