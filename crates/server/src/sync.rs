//! How changes travel between the browsers and the server. docs/SYNC.md explains it.

use std::{collections::HashSet, convert::Infallible, sync::Arc, time::Duration};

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
use futures_util::{StreamExt, stream};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    ai::settings::{self as ai_settings, Action, Settings},
    auth::Session,
    channel, cleanup,
    db::Name,
    delivery::{self, Publish, Reschedule, Resolve, Restore, Unschedule},
    group::{self, SaveGroup},
    http::{ApiError, App},
    id::Id,
    media, notify,
    person::{self, SavePerson},
    post::{self, DeletePost, SaveChannels, SavePost, SaveSettings, SaveVariant},
    posting_times::{self, SavePostingTimes},
};

/// In bytes, for a request with two versions of the longest post, in the longest UTF-8 characters.
pub const MAX_PUSH: usize = 10_000_000;
const PAGE_SIZE: i64 = 100;
/// Keeps proxies from closing a quiet connection, and shows both ends when the other one is gone.
const KEEP_ALIVE: Duration = Duration::from_secs(30);

/// The kinds of rows that are synced.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Entity {
    Post,
    Media,
    Channel,
    Delivery,
    AiAction,
    AiSettings,
    PostingTimes,
    Person,
    Group,
}

impl Entity {
    /// What browsers get to see of a row. `None` if it is gone.
    fn read(self, conn: &Connection, id: Id) -> rusqlite::Result<Option<Value>> {
        match self {
            Self::Post => post::read(conn, id).map(to_json),
            Self::Media => media::read(conn, id).map(to_json),
            Self::Channel => {
                let stored = channel::read(conn, id)?;
                Ok(to_json(stored.map(|stored| stored.channel)))
            }
            Self::Delivery => delivery::read(conn, id).map(to_json),
            Self::AiAction => ai_settings::read_action(conn, id).map(to_json),
            Self::AiSettings => ai_settings::read_synced(conn, id).map(to_json),
            Self::PostingTimes => posting_times::read(conn, id).map(to_json),
            Self::Person => person::read(conn, id).map(to_json),
            Self::Group => group::read(conn, id).map(to_json),
        }
    }
}

fn to_json(data: Option<impl Serialize>) -> Option<Value> {
    data.map(|data| serde_json::to_value(data).expect("rows can be written as JSON"))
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
    /// The browser sent it before, and got no answer.
    #[serde(default)]
    pub resent: bool,
    /// `None` if this version of Piggy does not know such a change.
    #[serde(flatten)]
    pub change: Option<Change>,
}

/// Browsers store these until they are online, so an old version may have written them. Never change
/// what one means: add a new one, or an optional field.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Change {
    SavePost(SavePost),
    DeletePost(DeletePost),
    SaveAltText {
        media: Id,
        /// Gets the copy if the text loses against another change.
        post: Id,
        base: String,
        text: String,
        /// The browser sends again what the AI wrote, because a backup was restored.
        #[serde(default)]
        by_ai: bool,
    },
    SaveChannels(SaveChannels),
    SaveVariant(SaveVariant),
    SaveSettings(SaveSettings),
    Publish(Publish),
    Unschedule(Unschedule),
    Reschedule(Reschedule),
    ResolveDelivery(Resolve),
    RestoreDelivery(Box<Restore>),
    SaveAiAction {
        action: Id,
        #[serde(flatten)]
        changes: Action,
    },
    ResetAiAction {
        action: Id,
    },
    SaveAiSettings(Settings),
    SavePostingTimes(SavePostingTimes),
    SavePerson(SavePerson),
    DeletePerson {
        person: Id,
    },
    SaveGroup(SaveGroup),
    DeleteGroup {
        group: Id,
    },
}

/// How a mutation came.
#[derive(Clone, Copy)]
pub struct Push {
    pub mutation: Id,
    pub resent: bool,
    /// The clock of the device, in milliseconds.
    pub now: Option<i64>,
    /// How long this server had been running then. What it does not remember from that time never arrived, because a
    /// backup is only restored between two starts.
    pub uptime: Duration,
}

impl Change {
    /// Returns what to tell the user, if something was refused or left out. Refuses before it writes.
    fn apply(self, conn: &Connection, push: Push) -> rusqlite::Result<Option<String>> {
        match self {
            Self::SavePost(edit) => post::save(conn, edit),
            Self::DeletePost(deletion) => post::delete(conn, &deletion),
            Self::SaveAltText {
                media,
                post,
                base,
                text,
                by_ai: false,
            } => media::save_alt_text(conn, media, post, &base, &text),
            Self::SaveAltText { media, text, .. } => media::restore_ai_text(conn, media, &text),
            Self::SaveChannels(edit) => post::save_channels(conn, edit),
            Self::SaveVariant(edit) => post::save_variant(conn, edit),
            Self::SaveSettings(edit) => post::save_settings(conn, edit),
            Self::Publish(request) => delivery::publish(conn, request, push),
            Self::Unschedule(request) => delivery::unschedule(conn, request),
            Self::Reschedule(request) => delivery::reschedule(conn, request, push),
            Self::ResolveDelivery(answer) => delivery::resolve(conn, &answer, push),
            Self::RestoreDelivery(lost) => delivery::restore(conn, *lost, push).map(|()| None),
            Self::SaveAiAction { action, changes } => {
                ai_settings::save_action(conn, action, changes)
            }
            Self::ResetAiAction { action } => {
                ai_settings::reset_action(conn, action).map(|()| None)
            }
            Self::SaveAiSettings(changes) => ai_settings::save(conn, changes),
            Self::SavePostingTimes(change) => posting_times::save(conn, change),
            Self::SavePerson(edit) => person::save(conn, edit),
            Self::DeletePerson { person } => person::delete(conn, person).map(|()| None),
            Self::SaveGroup(edit) => group::save(conn, edit),
            Self::DeleteGroup { group } => group::delete(conn, group).map(|()| None),
        }
    }

    /// The rows that this names. The browser wants to know their state even if they did not change.
    fn rows(&self, conn: &Connection) -> rusqlite::Result<Vec<(Entity, Id)>> {
        let post = match self {
            Self::SavePost(SavePost { post, .. })
            | Self::DeletePost(DeletePost { post, .. })
            | Self::SaveChannels(SaveChannels { post, .. })
            | Self::SaveVariant(SaveVariant { post, .. })
            | Self::SaveSettings(SaveSettings { post, .. }) => *post,
            Self::SaveAltText { media, post, .. } => {
                return Ok(vec![(Entity::Media, *media), (Entity::Post, *post)]);
            }
            Self::Publish(Publish { post, .. })
            | Self::Unschedule(Unschedule { post, .. })
            | Self::Reschedule(Reschedule { post, .. })
            | Self::ResolveDelivery(Resolve { post, .. }) => {
                let deliveries = delivery::ids_of_post(conn, *post)?.into_iter();
                let deliveries = deliveries.map(|id| (Entity::Delivery, id));
                return Ok([(Entity::Post, *post)]
                    .into_iter()
                    .chain(deliveries)
                    .collect());
            }
            Self::RestoreDelivery(lost) => {
                // Also the one that the server knows better.
                let mut ids = delivery::ids_of_post(conn, lost.post())?;
                ids.push(lost.id());
                return Ok(ids.into_iter().map(|id| (Entity::Delivery, id)).collect());
            }
            Self::SaveAiAction { action, .. } | Self::ResetAiAction { action } => {
                return Ok(vec![(Entity::AiAction, *action)]);
            }
            Self::SaveAiSettings(_) => return Ok(vec![(Entity::AiSettings, Id::NIL)]),
            Self::SavePostingTimes(_) => {
                return Ok(vec![(Entity::PostingTimes, Id::POSTING_TIMES)]);
            }
            Self::SavePerson(SavePerson { person, .. }) | Self::DeletePerson { person } => {
                return Ok(vec![(Entity::Person, *person)]);
            }
            Self::SaveGroup(SaveGroup { group, .. }) | Self::DeleteGroup { group } => {
                return Ok(vec![(Entity::Group, *group)]);
            }
        };
        Ok(vec![(Entity::Post, post)])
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
    /// The state of every row that the changes name or changed.
    pub rows: Vec<Row>,
}

/// Applies changes in order. A refused change does not stop the others. `now` is the clock of the
/// device, in milliseconds.
pub async fn apply(
    app: &App,
    mutations: Vec<Mutation>,
    now: Option<i64>,
) -> anyhow::Result<Applied> {
    let uptime = app.started_at.elapsed();
    let applied = app
        .write(move |conn| {
            let before = latest_seq(conn)?;
            let mut results = Vec::new();
            let mut rows = Vec::new();
            let mut moves = Vec::new();
            for Mutation { id, resent, change } in mutations {
                if let Some(Change::Reschedule(_)) = &change {
                    moves.push(id);
                }
                if let Some(change) = &change {
                    rows.extend(change.rows(conn)?);
                }
                let push = Push {
                    mutation: id,
                    resent,
                    now,
                    uptime,
                };
                let error = apply_once(conn, change, push)?;
                results.push(Outcome { id, error });
            }
            let changed = changed_since(conn, before, i64::MAX)?;
            notify::note_changed(conn, &changed, &moves)?;
            rows.extend(changed);
            let mut seen = HashSet::new();
            rows.retain(|row| seen.insert(*row));
            let rows = read_rows(conn, rows)?;
            Ok(Applied { results, rows })
        })
        .await?;
    let is_delivery = |row: &Row| row.entity == Entity::Delivery;
    if applied.rows.iter().any(is_delivery) {
        app.publisher.wake();
    }
    Ok(applied)
}

/// The oldest changes after `seq`.
fn changed_since(conn: &Connection, seq: i64, limit: i64) -> rusqlite::Result<Vec<(Entity, Id)>> {
    conn.prepare("SELECT entity, row_id FROM change WHERE seq > ?1 ORDER BY seq LIMIT ?2")?
        .query_map((seq, limit), |row| {
            Ok((row.get::<_, Name<_>>(0)?.0, row.get(1)?))
        })?
        .collect()
}

fn apply_once(
    conn: &Connection,
    change: Option<Change>,
    push: Push,
) -> rusqlite::Result<Option<String>> {
    let id = push.mutation;
    let answered = conn
        .query_row("SELECT error FROM mutation WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .optional()?;
    if let Some(error) = answered {
        return Ok(error);
    }
    let error = match change {
        Some(change) => change.apply(conn, push)?,
        None => Some("The server does not know this kind of change. Update Piggy.".into()),
    };
    conn.execute(
        "INSERT INTO mutation (id, error) VALUES (?1, ?2)",
        (id, &error),
    )?;
    Ok(error)
}

/// Whether the server remembers a mutation.
pub fn is_applied(conn: &Connection, mutation: Id) -> rusqlite::Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM mutation WHERE id = ?1)";
    conn.query_row(sql, [mutation], |row| row.get(0))
}

/// Gives a row a new seq, so that browsers fetch it. Call this for every row that changes, inside
/// [`App::write`].
pub fn touch(conn: &Connection, entity: Entity, id: Id) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO change (entity, row_id) VALUES (?1, ?2)",
        (Name(entity), id),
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
            (Name(entity), id),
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

fn read_rows(conn: &Connection, rows: Vec<(Entity, Id)>) -> rusqlite::Result<Vec<Row>> {
    let rows = rows.into_iter();
    rows.map(|(entity, id)| read_row(conn, entity, id))
        .collect()
}

#[derive(Deserialize)]
pub struct PushBody {
    mutations: Vec<Mutation>,
    /// The clock of the device, in milliseconds. It may be wrong, but it tells the age of a mutation.
    now: Option<i64>,
}

/// `POST /api/sync/push`
pub async fn push(
    State(app): State<Arc<App>>,
    body: Result<Json<PushBody>, JsonRejection>,
) -> Result<Json<Applied>, ApiError> {
    let Json(PushBody { mutations, now }) = body?;
    Ok(Json(apply(&app, mutations, now).await?))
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
            let rows = read_rows(conn, changed_since(conn, since, PAGE_SIZE)?)?;
            let seq = rows.last().map_or(latest, |row| row.seq);
            Ok(Pulled { rows, seq })
        })
        .await?;
    // Only after a browser that had everything already. The others still have to notice if a backup was
    // restored, and the cleanup adds changes that could hide it.
    if pulled.rows.is_empty() && pulled.seq == since {
        cleanup::run_if_due(&app).await;
        app.publisher.wake();
    }
    Ok(Json(pulled))
}

/// `GET /api/sync/events`: sends the latest seq now and after every change.
pub async fn events(
    State(app): State<Arc<App>>,
    Extension(session): Extension<Session>,
) -> impl IntoResponse {
    let mut latest_seq = app.latest_seq.subscribe();
    latest_seq.mark_changed();
    // From now on, somebody wants to know what became of posts.
    app.publisher.wake();
    let events = stream::unfold(latest_seq, |mut latest_seq| async {
        latest_seq.changed().await.ok()?;
        let seq = (*latest_seq.borrow_and_update())?;
        let event = Event::default().data(seq.to_string());
        Some((Ok::<_, Infallible>(event), latest_seq))
    });
    // The browser asks then what became of its session.
    let events = events.take_until(session.ended());
    // Without this, nginx holds the events back.
    let headers = [(HeaderName::from_static("x-accel-buffering"), "no")];
    let keep_alive = KeepAlive::new().interval(KEEP_ALIVE);
    (headers, Sse::new(events).keep_alive(keep_alive))
}
