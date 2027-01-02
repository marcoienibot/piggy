//! What became of each post on each channel. docs/SYNC.md explains the states.
//!
//! Only `publisher.rs` talks to the services. The changes here are what the user asks for, and they
//! work while a service cannot be reached.

use std::{
    collections::{HashMap, HashSet},
    mem,
    time::Duration,
};

use piggy_rules::{Report, Service, Severity};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use url::Url;

use crate::{
    ai::alt_text,
    channel::{self, Channel, Stored},
    connection,
    db::{Json, Name},
    id::Id,
    media, person,
    post::{self, Post},
    services::{Outlet, direct::words},
    sync::{self, Entity, Push, touch},
    time::{unix_now, unix_now_ms},
};

/// How old a "publish now" can get, in seconds. An offline device can send one much later. Piggy also publishes a
/// scheduled post by itself up to this late.
pub const MAX_AGE: i64 = 15 * 60;
/// How much older a request can be than its device says, in seconds: the time that it was on its way, and what the clock
/// of the device was set back by in between.
const AGE_MARGIN: i64 = 10 * 60;
/// How long before its time a post cannot be stopped any more, in seconds.
pub const UNSCHEDULE_MARGIN: i64 = 60;
/// After this many seconds, a post that is still waiting is not about to go out.
pub const OVERDUE: i64 = 60 * 60;
/// How many seconds can be between two posts that look as if they came at the same time.
const SAME_TIME: i64 = 30 * 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Delivery {
    pub post: Id,
    pub channel: Id,
    /// The `publish` or `reschedule` mutation that this is about. A new one takes over the delivery.
    pub request: Id,
    pub state: State,
    pub requested_at: i64,
    /// `None` to publish now.
    pub due_at: Option<i64>,
    pub published_at: Option<i64>,
    /// The service only reminds the user.
    pub reminder: bool,
    /// The user asked to unschedule it, and the service did not confirm that yet.
    pub canceling: bool,
    /// For the user.
    pub error: Option<String>,
    /// When the limit of the service ends.
    pub retry_at: Option<i64>,
    pub url: Option<String>,
    /// Exactly what was handed over.
    pub content: Content,
    /// The texts of the content as the user wrote them, if there are names from the address book in them.
    #[serde(default)]
    pub texts_with_names: Option<Vec<String>>,
    #[serde(skip)]
    pub submitted_at: Option<i64>,
    /// The post at the service. Browsers only keep it for [`restore`].
    pub remote_id: Option<String>,
    /// The posts of a thread that a network has published so far, by the ids that it gave them.
    #[serde(default)]
    pub parts: Vec<String>,
    /// When to ask the service about it, or to look for it. `None`: when the user wants to know. If it is
    /// pending: when to send it. `None`: at once.
    pub check_at: Option<i64>,
    /// An earlier attempt that could still turn up at the service.
    #[serde(default)]
    pub doubt: Option<Attempt>,
    /// What a network recognizes the post by, together with the place in the thread, so that it does not publish it
    /// again. `None`: `request`, for a delivery from before there was a key. Browsers have none for a request that
    /// no server has answered.
    #[serde(default)]
    pub key: Option<Id>,
    /// The draft at a network that becomes the post. It can only go out once, so a retry publishes the same one.
    #[serde(default)]
    pub draft: Option<Draft>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    pub id: String,
    /// Where the user finds it.
    pub url: Option<String>,
    /// What is in it, if an earlier request wrote it. `None`: the content of the delivery. The user can publish it at
    /// the network, and then this is what is online.
    #[serde(default)]
    pub content: Option<Content>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Waits for Piggy to send it to the service.
    Pending,
    /// Piggy is sending it. Written before the request leaves.
    Submitting,
    /// The service has it.
    Scheduled,
    Published,
    /// Certainly not published.
    Failed,
    /// It may have reached the service. On a manual channel: it is time, and only the user knows whether they have
    /// published it.
    Unknown,
    /// The user took it back.
    Canceled,
}

impl State {
    /// The post is or could be on the channel, so it must not be sent again.
    fn is_live(self) -> bool {
        !matches!(self, Self::Failed | Self::Canceled)
    }

    /// It is on its way, and not out.
    fn is_open(self) -> bool {
        self.is_live() && self != Self::Published
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Content {
    pub segments: Vec<Segment>,
    /// Without what is blank or not used. See [`piggy_rules::clean`].
    pub settings: Map<String, Value>,
}

impl Content {
    /// A number of six digits that another version of the post does not have, as good as certainly. It stays the same
    /// when a browser brings the content back.
    pub fn version(&self) -> u32 {
        let hash = Sha256::digest(serde_json::to_vec(self).unwrap_or_default());
        let start = hash.iter().take(4);
        start.fold(0, |number, byte| number << 8 | u32::from(*byte)) % 1_000_000
    }

    fn alt_texts(&self) -> impl Iterator<Item = (Id, String)> {
        let files = self.segments.iter().flat_map(|segment| &segment.media);
        files.map(|file| (file.id, file.alt_text.clone()))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub id: Id,
    pub text: String,
    pub media: Vec<Media>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub id: Id,
    pub alt_text: String,
}

/// A request to publish that got no clear answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Attempt {
    pub content: Content,
    pub reminder: bool,
    pub due_at: Option<i64>,
    pub submitted_at: i64,
    #[serde(default)]
    pub key: Option<Id>,
    /// Its content is the one of the attempt.
    #[serde(default)]
    pub draft: Option<Draft>,
    /// Piggy did not find it. But it can still arrive before the next attempt is due, so Piggy looks once more then.
    #[serde(default)]
    pub was_looked_for: bool,
}

impl Attempt {
    /// Whether the posts of the two can be mixed up.
    fn is_like(&self, other: &Self) -> bool {
        let time = |attempt: &Self| attempt.submitted_at.max(attempt.due_at.unwrap_or(0));
        let [own, others] = [self, other].map(|attempt| {
            let first = attempt.content.segments.first();
            words(first.map_or("", |segment| &segment.text))
        });
        own.eq(others) && (time(self) - time(other)).abs() <= SAME_TIME
    }
}

#[derive(Deserialize)]
pub struct Publish {
    pub post: Id,
    /// `None` to publish now.
    at: Option<i64>,
    /// In milliseconds, by the clock of the device.
    requested_at: i64,
    deliveries: Vec<Request>,
}

/// What the user saw for a channel when they published.
#[derive(Deserialize)]
struct Request {
    channel: Id,
    #[serde(flatten)]
    content: Content,
    /// As in [`Delivery`].
    #[serde(default)]
    texts_with_names: Option<Vec<String>>,
    reminder: bool,
}

#[derive(Deserialize)]
pub struct Unschedule {
    pub post: Id,
    deliveries: Vec<Seen>,
}

#[derive(Deserialize)]
pub struct Reschedule {
    pub post: Id,
    /// As in [`Publish`].
    at: Option<i64>,
    /// In milliseconds, by the clock of the device.
    requested_at: i64,
    deliveries: Vec<Seen>,
}

/// A delivery that the user saw.
#[derive(Deserialize)]
struct Seen {
    channel: Id,
    request: Id,
    /// If `request` is a new time that the browser has no answer to, the requests from before it. The server may have
    /// refused it, or never got it.
    #[serde(default)]
    earlier: Vec<Id>,
}

impl Seen {
    fn is_about(&self, request: Id) -> bool {
        self.request == request || self.earlier.contains(&request)
    }
}

/// The user looked at the service themselves, or published the post by hand.
#[derive(Deserialize)]
pub struct Resolve {
    pub post: Id,
    #[serde(flatten)]
    seen: Seen,
    published: bool,
    /// Where it is, if the user says so.
    #[serde(default)]
    url: Option<String>,
    /// In milliseconds, by the clock of the device. Older browsers do not say it.
    #[serde(default)]
    requested_at: Option<i64>,
}

/// What a browser knows about a delivery that the server may have lost with a restored backup.
#[derive(Deserialize)]
pub struct Restore {
    delivery: Lost,
}

#[derive(Deserialize)]
struct Lost {
    id: Id,
    #[serde(flatten)]
    delivery: Delivery,
}

impl Restore {
    pub fn id(&self) -> Id {
        self.delivery.id
    }

    pub fn post(&self) -> Id {
        self.delivery.delivery.post
    }
}

const COLUMNS: &str =
    "post_id, channel_id, request, state, requested_at, due_at, published_at, reminder,
    canceling, error, retry_at, url, content, submitted_at, remote_id, parts, check_at, doubt,
    key, draft, texts_with_names";

fn from_row(row: &rusqlite::Row) -> rusqlite::Result<Delivery> {
    Ok(Delivery {
        post: row.get("post_id")?,
        channel: row.get("channel_id")?,
        request: row.get("request")?,
        state: row.get::<_, Name<_>>("state")?.0,
        requested_at: row.get("requested_at")?,
        due_at: row.get("due_at")?,
        published_at: row.get("published_at")?,
        reminder: row.get("reminder")?,
        canceling: row.get("canceling")?,
        error: row.get("error")?,
        retry_at: row.get("retry_at")?,
        url: row.get("url")?,
        content: row.get::<_, Json<_>>("content")?.0,
        submitted_at: row.get("submitted_at")?,
        remote_id: row.get("remote_id")?,
        parts: row.get::<_, Json<_>>("parts")?.0,
        check_at: row.get("check_at")?,
        doubt: row.get::<_, Option<Json<_>>>("doubt")?.map(|json| json.0),
        key: row.get("key")?,
        draft: row.get::<_, Option<Json<_>>>("draft")?.map(|json| json.0),
        texts_with_names: row
            .get::<_, Option<Json<_>>>("texts_with_names")?
            .map(|json| json.0),
    })
}

pub fn read(conn: &Connection, id: Id) -> rusqlite::Result<Option<Delivery>> {
    let sql = format!("SELECT {COLUMNS} FROM delivery WHERE id = ?1");
    conn.query_row(&sql, [id], from_row).optional()
}

/// Notes that an attempt may be at the service, as [`Delivery::may_turn_up`] does. If the delivery is waiting to be
/// sent, Piggy looks at once. The row gets no new seq, which could hide from browsers that a backup was restored.
pub fn doubt(conn: &Connection, id: Id, attempt: &Attempt) -> rusqlite::Result<()> {
    let sql = "UPDATE delivery SET
        doubt = iif(doubt ->> 'was_looked_for', ?2, coalesce(doubt, ?2)),
        check_at = iif(state = 'pending', NULL, check_at) WHERE id = ?1";
    conn.execute(sql, (id, Json(attempt))).map(drop)
}

/// Makes the publisher ask the services about every post that they have, or only about those of a channel, without a new
/// seq, as in [`doubt`].
pub fn ask_about_scheduled(
    conn: &Connection,
    now: i64,
    channel: Option<Id>,
) -> rusqlite::Result<()> {
    let sql = "UPDATE delivery SET check_at = ?1
        WHERE state = 'scheduled' AND channel_id = coalesce(?2, channel_id)";
    conn.execute(sql, (now, channel)).map(drop)
}

fn write(conn: &Connection, id: Id, delivery: &Delivery) -> rusqlite::Result<()> {
    let sql = format!(
        "INSERT OR REPLACE INTO delivery (id, {COLUMNS})
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
             ?18, ?19, ?20, ?21, ?22)"
    );
    conn.execute(
        &sql,
        rusqlite::params![
            id,
            delivery.post,
            delivery.channel,
            delivery.request,
            Name(delivery.state),
            delivery.requested_at,
            delivery.due_at,
            delivery.published_at,
            delivery.reminder,
            delivery.canceling,
            delivery.error,
            delivery.retry_at,
            delivery.url,
            Json(&delivery.content),
            delivery.submitted_at,
            delivery.remote_id,
            Json(&delivery.parts),
            delivery.check_at,
            delivery.doubt.as_ref().map(Json),
            delivery.key,
            delivery.draft.as_ref().map(Json),
            delivery.texts_with_names.as_ref().map(Json),
        ],
    )
    .map(drop)
}

/// Changes a delivery if it is still in this state, and still about the same request. Returns whether it
/// was. Every change of a state goes through this, inside a transaction, so two of them never happen at once.
pub fn change(
    conn: &Connection,
    id: Id,
    request: Id,
    state: State,
    change: impl FnOnce(&mut Delivery),
) -> rusqlite::Result<bool> {
    let is_expected = |delivery: &Delivery| delivery.request == request && delivery.state == state;
    let Some(before) = read(conn, id)?.filter(is_expected) else {
        return Ok(false);
    };
    let mut delivery = before.clone();
    change(&mut delivery);
    if delivery != before {
        write(conn, id, &delivery)?;
        count_slot(conn, before.takes_slot(), &delivery)?;
        // Browsers do not care when Piggy asks about a post that the service has. It asks about many of them after a
        // start, and that many new seqs could hide from browsers that a backup was restored.
        let is_there = matches!(delivery.state, State::Scheduled | State::Published);
        let check_at = delivery.check_at;
        if !is_there || delivery != (Delivery { check_at, ..before }) {
            touch(conn, Entity::Delivery, id)?;
        }
    }
    Ok(true)
}

/// Notes which draft a network has for the post with this key now, whatever has become of the delivery in the meantime.
/// The user can have taken it back, or changed its time.
pub fn has_draft(conn: &Connection, id: Id, key: Id, draft: &Draft) -> rusqlite::Result<()> {
    let Some(now) = read(conn, id)?.filter(|now| now.key() == key) else {
        return Ok(());
    };
    change(conn, id, now.request, now.state, |delivery| {
        delivery.draft = Some(draft.clone());
    })
    .map(drop)
}

fn count_slot(conn: &Connection, before: bool, delivery: &Delivery) -> rusqlite::Result<()> {
    // Posts that were out by the last check are not in the number that Buffer gave.
    if delivery.takes_slot() != before
        && delivery.due_at > connection::checked_at(conn, Service::Buffer)?
    {
        channel::update(conn, delivery.channel, |channel| {
            if let Some(slots) = &mut channel.slots {
                slots.used = match delivery.takes_slot() {
                    true => slots.used + 1,
                    false => slots.used.saturating_sub(1),
                };
            }
        })?;
    }
    Ok(())
}

pub fn ids_of_post(conn: &Connection, post: Id) -> rusqlite::Result<Vec<Id>> {
    conn.prepare("SELECT id FROM delivery WHERE post_id = ?1")?
        .query_map([post], |row| row.get(0))?
        .collect()
}

fn find(conn: &Connection, post: Id, channel: Id) -> rusqlite::Result<Option<(Id, Delivery)>> {
    let sql = "SELECT id FROM delivery WHERE post_id = ?1 AND channel_id = ?2";
    let id = conn
        .query_row(sql, (post, channel), |row| row.get(0))
        .optional()?;
    let Some(id) = id else { return Ok(None) };
    Ok(read(conn, id)?.map(|delivery| (id, delivery)))
}

/// A delivery that the publisher has to look at.
pub struct Open {
    pub post: Id,
    pub outlet: Outlet,
    pub state: State,
    pub canceling: bool,
    pub check_at: Option<i64>,
}

pub fn open(conn: &Connection) -> rusqlite::Result<Vec<Open>> {
    let sql = "SELECT post_id, service, channel_id, data ->> 'platform', state, canceling, check_at
        FROM delivery JOIN channel ON channel.id = channel_id
        WHERE state IN ('pending', 'submitting', 'scheduled', 'unknown')
            OR (state = 'published' AND check_at IS NOT NULL)";
    conn.prepare(sql)?
        .query_map((), |row| {
            let platform: String = row.get(3)?;
            Ok(Open {
                post: row.get(0)?,
                outlet: Outlet::new(row.get::<_, Name<_>>(1)?.0, row.get(2)?, &platform),
                state: row.get::<_, Name<_>>(4)?.0,
                canceling: row.get(5)?,
                check_at: row.get(6)?,
            })
        })?
        .collect()
}

/// Threads that are published, but whose replies can still fail.
pub fn unfinished(
    conn: &Connection,
    outlet: Outlet,
) -> rusqlite::Result<Vec<(Id, Delivery, Stored)>> {
    let sql = format!(
        "SELECT id, {COLUMNS} FROM delivery WHERE state = 'published' AND check_at IS NOT NULL"
    );
    let deliveries = conn
        .prepare(&sql)?
        .query_map((), |row| Ok((row.get("id")?, from_row(row)?)))?
        .collect::<Result<_, _>>()?;
    with_channels(conn, deliveries, outlet)
}

pub fn in_state(conn: &Connection, state: State) -> rusqlite::Result<Vec<(Id, Delivery)>> {
    let sql = format!("SELECT id, {COLUMNS} FROM delivery WHERE state = ?1 ORDER BY id");
    conn.prepare(&sql)?
        .query_map([Name(state)], |row| Ok((row.get("id")?, from_row(row)?)))?
        .collect()
}

/// Those that can need the user. A thread that stopped always says why. Most that wait are for an account that works, and
/// there can be hundreds of them.
pub fn troubled(conn: &Connection) -> rusqlite::Result<Vec<(Id, Delivery)>> {
    // This fails if the words of the first condition are not the same as in the index.
    let sql = format!(
        "SELECT id, {COLUMNS} FROM delivery INDEXED BY troubled_delivery
         WHERE (state IN ('failed', 'unknown', 'pending') OR (state = 'published' AND error IS NOT NULL))
             AND (state != 'pending'
                 OR channel_id IN (SELECT id FROM channel WHERE data ->> 'state' = 'reconnect'))
         ORDER BY id"
    );
    conn.prepare(&sql)?
        .query_map((), |row| Ok((row.get("id")?, from_row(row)?)))?
        .collect()
}

/// Also the channels that they are for.
pub fn of_outlet(
    conn: &Connection,
    state: State,
    outlet: Outlet,
) -> rusqlite::Result<Vec<(Id, Delivery, Stored)>> {
    with_channels(conn, in_state(conn, state)?, outlet)
}

/// Those that go to a service or an account.
fn with_channels(
    conn: &Connection,
    deliveries: Vec<(Id, Delivery)>,
    outlet: Outlet,
) -> rusqlite::Result<Vec<(Id, Delivery, Stored)>> {
    let mut found = Vec::new();
    for (id, delivery) in deliveries {
        let channel = channel::read(conn, delivery.channel)?;
        let channel = channel.filter(|stored| stored.outlet() == outlet);
        found.extend(channel.map(|channel| (id, delivery, channel)));
    }
    Ok(found)
}

/// The posts on the channel of a delivery that belong to other deliveries. Servers of a network can use the same ids.
pub fn claimed(conn: &Connection, id: Id) -> rusqlite::Result<HashSet<String>> {
    let sql = "WITH other AS (SELECT * FROM delivery WHERE id != ?1
            AND channel_id = (SELECT channel_id FROM delivery WHERE id = ?1))
        SELECT remote_id FROM other WHERE remote_id IS NOT NULL
        UNION SELECT value FROM other, json_each(parts)";
    conn.prepare(sql)?
        .query_map([id], |row| row.get(0))?
        .collect()
}

/// The other deliveries on the channel of a delivery for which the SQL `condition` is true.
fn others(conn: &Connection, id: Id, condition: &str) -> rusqlite::Result<Vec<Delivery>> {
    let sql = format!(
        "SELECT {COLUMNS} FROM delivery WHERE id != ?1
            AND channel_id = (SELECT channel_id FROM delivery WHERE id = ?1) AND ({condition})"
    );
    let mut query = conn.prepare(&sql)?;
    query.query_map([id], from_row)?.collect()
}

/// Whether a post that looks like this attempt at a delivery can be the one of another delivery on its channel. That may
/// have sent the same text at the same time, and Piggy does not know what its post is called.
pub fn has_twin(conn: &Connection, id: Id, attempt: &Attempt) -> rusqlite::Result<bool> {
    let condition =
        "doubt IS NOT NULL OR (state IN ('unknown', 'published') AND remote_id IS NULL)";
    let can_be_it = |other: Delivery| {
        let is_lost = matches!(other.state, State::Unknown | State::Published);
        let last = (is_lost && other.remote_id.is_none()).then(|| other.attempt());
        let mut attempts = last.iter().chain(&other.doubt);
        attempts.any(|other| other.is_like(attempt))
    };
    Ok(others(conn, id, condition)?.into_iter().any(can_be_it))
}

/// Whether another post is being sent on the channel of a delivery, and only one that is `like` an attempt if there is
/// one. It can be online before its id is stored.
pub fn is_sending_other(
    conn: &Connection,
    id: Id,
    like: Option<&Attempt>,
) -> rusqlite::Result<bool> {
    let others = others(conn, id, "state = 'submitting'")?;
    let is_like = |other: &Delivery| like.is_none_or(|attempt| other.attempt().is_like(attempt));
    Ok(others.iter().any(is_like))
}

/// Whether something of the post is still on its way.
pub fn is_open(conn: &Connection, post: Id) -> rusqlite::Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM delivery
        WHERE post_id = ?1 AND state IN ('pending', 'submitting', 'scheduled', 'unknown'))";
    conn.query_row(sql, [post], |row| row.get(0))
}

/// Whether the post that has this image is on its way, and stays as it is until then.
pub fn is_locked(conn: &Connection, image: Id) -> rusqlite::Result<bool> {
    // The JSON has an id nowhere else.
    let sql = "SELECT EXISTS (SELECT 1 FROM delivery LEFT JOIN post ON post.id = post_id
        WHERE state IN ('pending', 'submitting', 'scheduled', 'unknown')
            AND (instr(content, ?1) OR instr(segments, ?1) OR instr(variants, ?1)))";
    conn.query_row(sql, [image], |row| row.get(0))
}

/// Whether this image went out.
pub fn is_published(conn: &Connection, image: Id) -> rusqlite::Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM delivery
        WHERE state = 'published' AND instr(content, ?1))";
    conn.query_row(sql, [image], |row| row.get(0))
}

/// SQL: the post `post.id` is out, on its way, or an attempt that failed could still turn up.
pub const MAY_BE_OUT: &str = "EXISTS (SELECT 1 FROM delivery WHERE post_id = post.id
    AND (state NOT IN ('failed', 'canceled') OR doubt IS NOT NULL))";

/// Whether changing the post could be too late. It is also true for everything that [`is_open`] and [`is_locked`]
/// say.
pub fn may_be_out(conn: &Connection, post: Id) -> rusqlite::Result<bool> {
    let sql = format!("SELECT EXISTS (SELECT 1 FROM post WHERE id = ?1 AND {MAY_BE_OUT})");
    conn.query_row(&sql, [post], |row| row.get(0))
}

/// What a channel would get if the post were published now.
pub struct Preview {
    pub content: Content,
    pub reminder: bool,
    /// What is wrong with it.
    pub report: Report,
}

/// Works without asking the service.
pub fn preview(
    conn: &Connection,
    post: &Post,
    channel_id: Id,
    channel: &Channel,
) -> rusqlite::Result<Preview> {
    let variant = post.variants.get(&channel_id);
    let reminder = channel.reminder(variant.and_then(|variant| variant.reminder));
    let settings = variant.map_or_else(Map::new, |variant| variant.settings.clone());
    let people = person::all(conn)?;
    let mut segments = Vec::new();
    for segment in post.segments_for(channel_id) {
        let mut files = Vec::new();
        for id in &segment.media_ids {
            if let Some(media::Media { alt_text, .. }) = media::read(conn, *id)? {
                files.push(Media { id: *id, alt_text });
            }
        }
        segments.push(Segment {
            id: segment.id,
            text: piggy_rules::write_out(&segment.text, &channel.platform, &people).text,
            media: files,
        });
    }
    let content = Content { segments, settings };
    let (content, report) = check(conn, channel, content, reminder)?;
    Ok(Preview {
        content,
        reminder,
        report,
    })
}

/// Removes the settings that do not count, and finds what is wrong with the rest.
fn check(
    conn: &Connection,
    channel: &Channel,
    mut content: Content,
    reminder: bool,
) -> rusqlite::Result<(Content, Report)> {
    let mut segments = Vec::new();
    for segment in &content.segments {
        let mut files = Vec::new();
        for Media { id, alt_text } in &segment.media {
            if let Some(file) = media::read(conn, *id)? {
                files.push(file.to_check(alt_text));
            }
        }
        segments.push(piggy_rules::Segment {
            text: segment.text.clone(),
            media: files,
        });
    }
    let mut post = piggy_rules::Post {
        service: channel.service,
        platform: channel.platform.clone(),
        segments,
        settings: content.settings.into(),
        reported_limit: channel.text_limit,
        reminder,
    };
    post.settings = piggy_rules::clean(&post);
    let report = piggy_rules::check(&post);
    content.settings = match post.settings {
        Value::Object(settings) => settings,
        _ => Map::new(),
    };
    Ok((content, report))
}

/// Hands exactly what the user saw to the publisher. What cannot be published becomes a failed
/// delivery, so that every device shows it. Returns what to tell the user about the rest.
pub fn publish(
    conn: &Connection,
    publish: Publish,
    push: Push,
) -> rusqlite::Result<Option<String>> {
    let post = post::read(conn, publish.post)?.filter(|post| post.deleted_at.is_none());
    let Some(post) = post else {
        return Ok(Some(
            "This post was not published, because it was deleted.".into(),
        ));
    };
    let now = unix_now();
    let age = age(push, publish.requested_at);
    let mut errors = Vec::new();
    // The alt texts that go out, if anything does.
    let mut sent = None;
    for request in publish.deliveries {
        let Request {
            channel: channel_id,
            content,
            texts_with_names,
            reminder,
        } = request;
        let Some(stored) = channel::read(conn, channel_id)? else {
            errors.push("A channel was left out, because it is not connected any more.".into());
            continue;
        };
        let outlet = stored.outlet();
        let channel = stored.channel;
        let before = find(conn, publish.post, channel_id)?;
        if let Some((_, before)) = &before
            && before.state.is_live()
        {
            errors.push(is_live(before.state, channel.platform_name(), outlet));
            continue;
        }
        // Nobody would see that it failed.
        if !post.channels.contains(&channel_id) {
            errors.push(format!(
                "The post was not published on {}, because this channel was taken out of it on another device.",
                channel.platform_name()
            ));
            continue;
        }

        let (content, _) = check(conn, &channel, content, reminder)?;
        let mut preview = preview(conn, &post, channel_id, &channel)?;
        ignore_unseen_ai(conn, &mut preview.content, &content)?;
        let is_what_the_user_saw = preview.content == content && preview.reminder == reminder;
        let problem = if let Some(reason) = too_late(outlet, publish.at, now - age, now) {
            Some(reason.into())
        } else if !is_what_the_user_saw {
            Some(
                "This post was changed on another device. Look at it again before you publish it."
                    .into(),
            )
        } else {
            channel.not_ready().or_else(|| problems(&preview.report))
        };
        let may_be_sent = may_be_sent(push, publish.requested_at, publish.at, outlet, now);
        let requested_at = before
            .as_ref()
            .map_or(now - age, |(_, before)| before.next_requested_at(now - age));
        // If the first attempt was only slow, a network answers with that one instead of publishing the same twice.
        let same = before
            .as_ref()
            .filter(|(_, before)| before.content == content);
        let key = same.map_or(push.mutation, |(_, before)| before.key());
        let (id, doubt, draft) = match before {
            Some((id, mut before)) => (id, before.doubt.take(), before.leave_draft()),
            None => (Id::new(), None, None),
        };
        // It is from before Piggy knew that the user publishes there by hand.
        let doubt = doubt.filter(|_| !outlet.is_manual());
        let mut delivery = Delivery {
            post: publish.post,
            channel: channel_id,
            request: push.mutation,
            state: State::Pending,
            requested_at,
            due_at: publish.at,
            published_at: None,
            reminder,
            canceling: false,
            error: None,
            retry_at: None,
            url: None,
            content,
            texts_with_names,
            submitted_at: None,
            remote_id: None,
            parts: Vec::new(),
            check_at: None,
            doubt,
            key: Some(key),
            draft,
        };
        delivery.start(outlet, problem, may_be_sent, now);
        if delivery.state.is_live() {
            sent.get_or_insert_with(HashMap::new)
                .extend(delivery.content.alt_texts());
        }
        write(conn, id, &delivery)?;
        touch(conn, Entity::Delivery, id)?;
    }
    if let Some(sent) = sent {
        alt_text::freeze(conn, &post, &sent)?;
    }
    Ok(sentences(errors))
}

/// How long ago the user asked for something, in seconds.
fn age(push: Push, requested_at: i64) -> i64 {
    (push.now.unwrap_or_else(unix_now_ms) - requested_at).max(0) / 1000
}

/// Whether the server may have lost with a backup that it sent a post as it was asked to. `at` is when it goes out.
fn may_be_sent(push: Push, requested_at: i64, at: Option<i64>, outlet: Outlet, now: i64) -> bool {
    let is_early = outlet.is_direct() && at > Some(now);
    // If only the user can look for it, they are not asked about a device that was offline.
    let can_look = outlet.can_look() || !is_new(push, requested_at);
    push.resent && !is_early && !outlet.is_manual() && can_look
}

/// Whether the server would know of a request, because the user made it after the start. The clock of the server says
/// nothing here, because it can be corrected.
fn is_new(push: Push, requested_at: i64) -> bool {
    push.now >= Some(requested_at)
        && Duration::from_secs((age(push, requested_at) + AGE_MARGIN) as u64) < push.uptime
}

/// The AI can write an alt text after the user pressed the button. That is not a change that they have to look
/// at, because it does not go out.
fn ignore_unseen_ai(conn: &Connection, now: &mut Content, seen: &Content) -> rusqlite::Result<()> {
    let seen: HashMap<Id, String> = seen.alt_texts().collect();
    for file in now
        .segments
        .iter_mut()
        .flat_map(|segment| &mut segment.media)
    {
        let Some(alt_text) = seen.get(&file.id) else {
            continue;
        };
        if media::read(conn, file.id)?.is_some_and(|media| !media.is_described_by_user()) {
            file.alt_text.clone_from(alt_text);
        }
    }
    Ok(())
}

const TOO_LATE: &str = "You wanted to publish this a while ago, but Piggy could not do it then. Publish it again if you still want to.";
const ANOTHER: &str = "Another version of this post is online, and not the one that you see here.";
const REPLACED: &str = "This post was published again or got another time on another device in the meantime. Look at it again before you change it.";
const NOT_SCHEDULED: &str = "This post is not scheduled any more, so its time was not changed.";
const NO_ACCOUNT: &str = "A backup was restored that does not have this account. Add the account again in the settings, and then publish the post again.";
const MISSED: &str =
    "The time that you chose has passed, and Piggy could not publish the post in time.";

fn is_live(state: State, platform: &str, outlet: Outlet) -> String {
    match state {
        State::Published => format!(
            "The post is already published on {platform}, so it was not published there again."
        ),
        State::Unknown if !outlet.is_manual() => {
            format!("The post may be on {platform} already, so it was not sent there again.")
        }
        _ => format!(
            "The post is already scheduled on {platform}, so it was not scheduled there again."
        ),
    }
}

fn problems(report: &Report) -> Option<String> {
    let errors = report.problems.iter();
    let errors = errors.filter(|problem| problem.severity == Severity::Error);
    sentences(errors.map(|problem| problem.message.clone()).collect())
}

/// One text without repetitions.
fn sentences(mut sentences: Vec<String>) -> Option<String> {
    let mut seen = HashSet::new();
    sentences.retain(|sentence| seen.insert(sentence.clone()));
    (!sentences.is_empty()).then(|| sentences.join(" "))
}

/// Why it is too late to send a post, if that is so. The services take a scheduled post only before its time, and
/// Piggy sends it itself when it is due, or a bit later if it could not do it then. For the user, it is never too late.
fn too_late(
    outlet: Outlet,
    due_at: Option<i64>,
    requested_at: i64,
    now: i64,
) -> Option<&'static str> {
    match due_at {
        _ if outlet.is_manual() => None,
        Some(due_at) if outlet.is_direct() => (now - due_at > MAX_AGE).then_some(MISSED),
        Some(due_at) => (due_at <= now).then_some(MISSED),
        None => (now - requested_at > MAX_AGE).then_some(TOO_LATE),
    }
}

impl Delivery {
    /// When the post goes out, or went out, as far as Piggy knows.
    pub fn time(&self) -> i64 {
        self.due_at.unwrap_or_else(|| self.sent_at())
    }

    fn sent_at(&self) -> i64 {
        self.submitted_at.unwrap_or(self.requested_at)
    }

    /// Lets it wait for its time, unless there is a `problem`. Nobody may know whether it was sent.
    fn start(&mut self, outlet: Outlet, problem: Option<String>, may_be_sent: bool, now: i64) {
        self.state = match problem {
            None => State::Pending,
            // Piggy looks before it says no.
            Some(_) if may_be_sent => State::Unknown,
            Some(_) => State::Failed,
        };
        self.error = problem;
        self.check_at = match self.state {
            State::Unknown => Some(now),
            // Piggy looks for an earlier attempt at once, while the user is there.
            State::Pending if outlet.is_direct() && self.doubt.is_none() => self.due_at,
            _ => None,
        };
        if self.state == State::Unknown {
            self.may_have_been_sent();
        }
        if may_be_sent && self.state == State::Pending {
            let attempt = self.lost_attempt(self.due_at);
            self.may_turn_up(attempt);
        }
    }

    /// What is at the service if it was sent as it is, and the server lost that with a backup.
    fn lost_attempt(&self, due_at: Option<i64>) -> Attempt {
        Attempt {
            content: self.content.clone(),
            due_at,
            ..self.attempt()
        }
    }

    /// A server may have sent the post `at` a time that is refused now, and lost that with a backup. If there are several
    /// such times, the earliest one counts, because Piggy looks for posts from then on.
    fn may_have_moved(&mut self, seen: &Seen, at: i64, requested_at: i64) {
        // Another time leaves the key as it is, and so does a retry with the same content.
        let key = self.key();
        let is_same = seen.is_about(self.request) || seen.is_about(key);
        let is_it = |doubt: &&mut Attempt| {
            let of_doubt = doubt.key;
            of_doubt.is_some_and(|other| seen.is_about(other) || (is_same && other == key))
        };
        if is_same && self.state == State::Unknown {
            self.due_at = Some(self.time().min(at));
            self.submitted_at = Some(self.sent_at().min(requested_at));
        } else if let Some(doubt) = self.doubt.as_mut().filter(is_it) {
            doubt.due_at = Some(doubt.due_at.unwrap_or(doubt.submitted_at).min(at));
            doubt.submitted_at = doubt.submitted_at.min(requested_at);
            doubt.was_looked_for = false;
        } else if is_same {
            let attempt = self.lost_attempt(Some(at));
            self.may_turn_up(Attempt {
                submitted_at: requested_at,
                ..attempt
            });
        }
        if self.state == State::Pending && self.is_in_doubt() {
            // Piggy looks at once.
            self.check_at = None;
        }
    }

    /// When the request was made that takes over the delivery. It is always later than the one before, because the
    /// later one counts after a backup was restored, and two devices can ask in the same second.
    fn next_requested_at(&self, requested_at: i64) -> i64 {
        requested_at.max(self.requested_at + 1)
    }

    /// Why it is too late to send this, if that is so.
    pub fn is_late(&self, outlet: Outlet, now: i64) -> Option<&'static str> {
        too_late(outlet, self.due_at, self.requested_at, now)
    }

    /// Piggy keeps it until it is due, so nobody else can have it yet.
    pub fn is_kept(&self, outlet: Outlet, now: i64) -> bool {
        outlet.is_direct() && self.state == State::Pending && self.due_at > Some(now)
    }

    /// Lets it wait until it is due. Returns whether it has to.
    pub fn waits(&mut self, outlet: Outlet, now: i64) -> bool {
        let is_kept = self.is_kept(outlet, now);
        if is_kept {
            self.check_at = self.due_at;
            self.error = None;
        }
        is_kept
    }

    /// A backup was restored. On a manual channel, nobody has to look for it. It waits for its time again, also if that has
    /// passed, and then the publisher asks the user.
    pub fn starts_over(&mut self) {
        let is_over = mem::take(&mut self.canceling);
        self.state = if is_over {
            State::Canceled
        } else {
            State::Pending
        };
        self.check_at = self.due_at.filter(|_| !is_over);
        self.error = None;
        self.doubt = None;
    }

    pub fn key(&self) -> Id {
        self.key.unwrap_or(self.request)
    }

    /// Piggy has to look for an earlier attempt, and did not do that yet.
    pub fn is_in_doubt(&self) -> bool {
        let doubt = self.doubt.as_ref();
        doubt.is_some_and(|attempt| !attempt.was_looked_for)
    }

    /// Notes that an attempt may be at the service, unless there is an earlier one that Piggy did not look for yet.
    pub fn may_turn_up(&mut self, attempt: Attempt) {
        if !self.is_in_doubt() {
            self.doubt = Some(attempt);
        }
    }

    /// An earlier attempt is in doubt, and the network takes only one of the two. So this one can go out without another
    /// look, and Piggy looks for both if the network has one of them.
    pub fn has_rival(&self, outlet: Outlet) -> bool {
        outlet.takes_ids() && self.doubt.is_some()
    }

    /// The attempt in doubt was going to publish the same draft, which can only go out once.
    pub fn shares_draft(&self) -> bool {
        let of_doubt = self.doubt.as_ref().and_then(|doubt| doubt.draft.as_ref());
        let ids = (self.draft.as_ref(), of_doubt);
        matches!(ids, (Some(own), Some(other)) if own.id == other.id)
    }

    /// For comparing two deliveries of a post on the same channel: the greater one is what is known later.
    fn progress(&self) -> impl PartialOrd {
        let step = match self.state {
            State::Pending => 0,
            State::Published => 2,
            _ => 1,
        };
        // The ids of requests that were made in the same second have their order.
        (self.requested_at, self.request, step)
    }

    /// Why it cannot get another time, if that is so.
    fn keeps_time(&self, seen: &Seen, stored: &Stored) -> Option<String> {
        let (platform, outlet) = (stored.channel.platform_name(), stored.outlet());
        if !seen.is_about(self.request) {
            return Some(REPLACED.into());
        }
        match self.state {
            State::Pending if outlet.is_direct() => None,
            State::Pending | State::Scheduled => Some(format!(
                "{outlet} has this post, so you have to unschedule it to change its time."
            )),
            State::Submitting => Some(format!(
                "The post is going out on {platform} already, so its time cannot be changed any more."
            )),
            State::Published => Some(format!(
                "The post is already published on {platform}, so its time was not changed."
            )),
            State::Unknown if outlet.is_manual() => Some(format!(
                "It is time to post this on {platform} already, so its time was not changed."
            )),
            State::Unknown => Some(format!(
                "The post may be on {platform} already, so its time was not changed."
            )),
            State::Failed | State::Canceled => Some(NOT_SCHEDULED.into()),
        }
    }

    /// The service is publishing it, or will before a request can stop it.
    pub fn goes_out_now(&self, now: i64) -> bool {
        let time = self.time();
        now > time - UNSCHEDULE_MARGIN && now < time + OVERDUE
    }

    /// The service has it, and it is not due.
    pub fn is_waiting(&self, now: i64) -> bool {
        self.state == State::Scheduled && self.time() > now
    }

    /// It counts against the limit of scheduled posts.
    fn takes_slot(&self) -> bool {
        self.state == State::Scheduled && self.due_at.is_some()
    }

    /// What can be at the service now.
    pub fn attempt(&self) -> Attempt {
        let mut draft = self.draft.clone();
        let mut content = draft.as_mut().and_then(|draft| draft.content.take());
        // Piggy looks for an attempt that never had this draft. Only a retry uses it again.
        if self.state == State::Unknown && content.is_some() {
            (draft, content) = (None, None);
        }
        Attempt {
            content: content.unwrap_or_else(|| self.content.clone()),
            reminder: self.reminder,
            due_at: self.due_at,
            submitted_at: self.sent_at(),
            key: Some(self.key()),
            draft,
            was_looked_for: false,
        }
    }

    /// Nobody knows whether the network got this. If not, its draft still has what an earlier attempt wrote into it, and
    /// the user can have published that.
    fn may_have_been_sent(&mut self) {
        let content = self.draft.as_mut().and_then(|draft| draft.content.take());
        if let Some(content) = content {
            let own = self.attempt();
            self.may_turn_up(Attempt { content, ..own });
        }
    }

    /// The network does not have the draft with this id any more.
    pub fn lost_draft(&mut self, id: &str) {
        let of_doubt = self.doubt.as_mut().map(|doubt| &mut doubt.draft);
        for draft in [Some(&mut self.draft), of_doubt].into_iter().flatten() {
            draft.take_if(|draft| draft.id == id);
        }
    }

    /// Takes out the draft for a delivery with other content.
    pub fn leave_draft(&mut self) -> Option<Draft> {
        let mut draft = self.draft.take()?;
        draft.content.get_or_insert_with(|| self.content.clone());
        Some(draft)
    }
}

/// Takes posts back. The publisher does it if the service has them already. Returns what to tell the
/// user about the ones that cannot be stopped any more.
pub fn unschedule(conn: &Connection, request: Unschedule) -> rusqlite::Result<Option<String>> {
    let now = unix_now();
    let mut errors = Vec::new();
    for seen in request.deliveries {
        let Some((id, delivery)) = find(conn, request.post, seen.channel)? else {
            continue;
        };
        if !seen.is_about(delivery.request) {
            errors.push(REPLACED.into());
            continue;
        }
        let Delivery { request, state, .. } = delivery;
        let channel = channel::read(conn, seen.channel)?;
        let is_manual = channel
            .as_ref()
            .is_some_and(|stored| stored.outlet().is_manual());
        let too_late = match state {
            // Nobody else has it.
            State::Unknown if is_manual => {
                change(conn, id, request, state, |delivery| {
                    delivery.state = State::Canceled;
                })?;
                false
            }
            State::Pending => {
                change(conn, id, request, state, |delivery| {
                    delivery.error = None;
                    delivery.check_at = None;
                    // Otherwise it stays what the user took back, and a retry looks once more.
                    if delivery.is_in_doubt() && delivery.is_earlier_attempt() {
                        delivery.canceling = true;
                    } else {
                        delivery.state = State::Canceled;
                    }
                })?;
                false
            }
            State::Submitting | State::Scheduled if delivery.goes_out_now(now) => true,
            State::Submitting | State::Scheduled | State::Unknown => {
                change(conn, id, request, state, |delivery| {
                    delivery.canceling = true;
                    delivery.error = None;
                    delivery.retry_at = None;
                    if state == State::Unknown {
                        delivery.check_at.get_or_insert(now);
                    }
                })?;
                false
            }
            State::Published => true,
            State::Failed | State::Canceled => false,
        };
        if too_late {
            let platform = channel
                .as_ref()
                .map(|stored| stored.channel.platform_name());
            let platform = platform.unwrap_or("this channel");
            errors.push(format!(
                "The post is going out on {platform} already, so it cannot be stopped any more."
            ));
        }
    }
    Ok(sentences(errors))
}

/// Gives a post that Piggy keeps another time. It is never taken back for that, and what goes out stays the same, whatever
/// has changed since. The user sees one time for the whole post, so either all of the channels get the new one, or none.
/// Returns what to tell the user, if it was refused.
pub fn reschedule(
    conn: &Connection,
    request: Reschedule,
    push: Push,
) -> rusqlite::Result<Option<String>> {
    let now = unix_now();
    let at = request.at;
    let requested_at = now - age(push, request.requested_at);
    let mut errors = Vec::new();
    let mut found = Vec::new();
    let mut named = HashSet::new();
    for seen in request.deliveries {
        named.insert(seen.channel);
        let delivery = find(conn, request.post, seen.channel)?;
        let (Some((id, delivery)), Some(stored)) = (delivery, channel::read(conn, seen.channel)?)
        else {
            errors.push(NOT_SCHEDULED.into());
            continue;
        };
        errors.extend(delivery.keeps_time(&seen, &stored));
        found.push((id, delivery, seen, stored.outlet()));
    }
    for id in ids_of_post(conn, request.post)? {
        let other = read(conn, id)?;
        if other.is_some_and(|other| other.state.is_open() && !named.contains(&other.channel)) {
            errors.push(REPLACED.into());
        }
    }
    let is_refused = !errors.is_empty();
    for (id, mut delivery, seen, outlet) in found {
        let may_be_sent = may_be_sent(push, request.requested_at, at, outlet, now);
        if is_refused {
            // Nobody looks for it if the post is over, and no agent can change the post as long as it may be out.
            let matters = delivery.state.is_live() || !is_new(push, request.requested_at);
            if may_be_sent && matters && delivery.state != State::Published {
                delivery.may_have_moved(&seen, at.unwrap_or(requested_at), requested_at);
                // There is no new seq, as in [`doubt`].
                write(conn, id, &delivery)?;
            }
            continue;
        }
        // What is being prepared for the old time stops, because it is about the old request.
        change(conn, id, delivery.request, State::Pending, |delivery| {
            delivery.key = Some(delivery.key());
            delivery.request = push.mutation;
            delivery.requested_at = delivery.next_requested_at(requested_at);
            delivery.due_at = at;
            // By the press itself, because the time above can be a later one.
            let problem = too_late(outlet, at, requested_at, now).map(str::to_owned);
            delivery.start(outlet, problem, may_be_sent, now);
            if delivery.state == State::Pending && !delivery.is_in_doubt() {
                // If Piggy has looked for an earlier attempt, it does that once more when the post is due.
                delivery.check_at = at;
            }
        })?;
    }
    Ok(sentences(errors))
}

/// Returns what to tell the user, if it was refused.
pub fn resolve(
    conn: &Connection,
    answer: &Resolve,
    push: Push,
) -> rusqlite::Result<Option<String>> {
    let seen = &answer.seen;
    let stored = channel::read(conn, seen.channel)?;
    let outlet = stored.as_ref().map(Stored::outlet);
    let can_look = outlet.is_none_or(Outlet::can_look);
    let takes_ids = outlet.is_some_and(Outlet::takes_ids);
    let is_manual = outlet.is_some_and(Outlet::is_manual);
    // The user has published it by hand, so it is there, whatever the server or another device wanted in the meantime.
    let is_certain = is_manual && answer.published;
    let (id, delivery) = match find(conn, answer.post, seen.channel)? {
        // Another time leaves the key as it is, and so does another request with the same content.
        Some((_, delivery))
            if !seen.is_about(delivery.request)
                && !(is_certain && seen.is_about(delivery.key())) =>
        {
            return Ok(Some(REPLACED.into()));
        }
        Some((id, delivery))
            if delivery.state == State::Unknown
                || (is_certain && delivery.state != State::Published) =>
        {
            (id, delivery)
        }
        None if let Some(stored) = stored.filter(|_| is_certain) => {
            let (network, name) = (stored.channel.platform_name(), &stored.channel.name);
            return Ok(Some(format!(
                "Piggy could not save that you have posted this on {network} ({name}). You do not have to publish it again. Choose only this channel in the draft, press “Post it by hand now”, and then “Mark as posted”."
            )));
        }
        _ => return Ok(Some("Piggy knows by now what became of this post.".into())),
    };
    // Every page that shows the post has a link to it.
    if answer
        .url
        .as_deref()
        .is_some_and(|url| !is_web_address(url))
    {
        return Ok(Some(
            "The link to the post is not a web address. Nothing was changed.".into(),
        ));
    }
    let now = unix_now();
    // A request without a time can count as a bit later than it was made, and its post is due anyway.
    if answer.published && !is_manual && delivery.due_at > Some(now) {
        return Ok(Some(
            "This post is not due yet. If it is there, wait until it went out, and say so then."
                .into(),
        ));
    }
    change(conn, id, delivery.request, delivery.state, |delivery| {
        if answer.published {
            let said_at = now - answer.requested_at.map_or(0, |at| age(push, at));
            delivery.published_at = Some(if is_manual {
                said_at
            } else {
                delivery.time().min(now)
            });
            delivery.state = State::Published;
            // Piggy knows the address only if it has found another version there.
            let is_another = delivery.url.is_some();
            delivery.error = is_another.then(|| ANOTHER.into());
            if answer.url.is_some() {
                delivery.url.clone_from(&answer.url);
            }
        } else {
            if !can_look {
                // Nobody knows better than the user, so they are not asked about the same attempt again.
                let key = delivery.key();
                delivery.doubt.take_if(|doubt| doubt.key == Some(key));
            } else if takes_ids || delivery.check_at.is_some() {
                // Piggy did not finish looking. Otherwise the user knows better than another look, which would only
                // find the same again. But where Piggy asks for ids, it sees if the user has deleted only a part. The
                // longer attempt has more ids.
                let attempt = delivery.attempt();
                let amount = |attempt: &Attempt| attempt.content.segments.len();
                let is_longer = |doubt: &Attempt| takes_ids && amount(doubt) > amount(&attempt);
                if !delivery.doubt.as_ref().is_some_and(is_longer) {
                    delivery.doubt = Some(attempt);
                }
            } else {
                // Another look for the attempt before would find the same draft again.
                if delivery.shares_draft() {
                    delivery.doubt = None;
                }
                delivery.draft = None;
            }
            delivery.is_gone("The post did not arrive. You can publish it again.", None);
        }
        delivery.canceling = false;
        delivery.check_at = None;
    })?;
    Ok(None)
}

/// Whether an address is safe for a link. One such as `javascript:` would run in Piggy.
fn is_web_address(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

/// What to do with a delivery that a browser brings back, if the server has another one there.
enum Choice {
    /// The server knows more.
    Keep,
    /// The server keeps its own, and Piggy looks for the other one before it sends anything there.
    Look,
    /// The browser knows more.
    Replace,
}

/// Buffer and Postiz still have what they got, so Piggy can ask them.
fn choose(known: &Delivery, lost: &Delivery) -> Choice {
    if known.request == lost.request {
        // Another browser brought it back.
        return Choice::Keep;
    }
    let came_first = lost.requested_at < known.requested_at;
    if known.state.is_live() && (lost.state == State::Unknown || came_first) {
        // This one can still go out, so it stays. The other one may never have arrived, or came first.
        Choice::Look
    } else {
        Choice::Replace
    }
}

/// Nobody but Piggy has the posts of direct accounts. So only a browser can say what became of one after the backup
/// was made, and the latest that anybody knows counts. `is_applied` if the server remembers the lost request.
fn choose_direct(known: &Delivery, lost: &Delivery, now: i64, is_applied: bool) -> Choice {
    // It is out, or cannot be stopped any more.
    let is_out = matches!(known.state, State::Submitting | State::Published);
    // Otherwise only this browser knows that it sent the request.
    let has_answer = lost.key.is_some();
    let may_be_out =
        lost.state.is_live() && !(lost.state == State::Pending && lost.due_at > Some(now));
    // Both know the same request, but this browser saw more posts of the thread go out.
    let is_further = known.request == lost.request
        && lost.parts.len() > known.parts.len()
        && lost.parts.starts_with(&known.parts);
    // The known request is a later one that is over. So this one only leaves a doubt, unless its posts are certainly
    // out, or there is a doubt already and Piggy has to look for both.
    let leaves_doubt = lost.progress() < known.progress()
        && lost.state != State::Published
        && lost.parts.is_empty()
        && !known.is_in_doubt();
    if is_further && known.state != State::Submitting {
        // Also if the server took the beginning of the thread from another browser, and called that published.
        Choice::Replace
    } else if !is_out && has_answer && lost.progress() > known.progress() {
        Choice::Replace
    } else if is_applied || !may_be_out || known.request == lost.request {
        Choice::Keep
    } else if known.state.is_live() || leaves_doubt {
        Choice::Look
    } else {
        Choice::Replace
    }
}

/// Brings back what a browser knows, so that nothing is published twice after a backup was restored.
pub fn restore(conn: &Connection, restore: Restore, push: Push) -> rusqlite::Result<()> {
    let Lost { id, delivery: lost } = restore.delivery;
    let now = unix_now();
    let channel = channel::read(conn, lost.channel)?;
    let outlet = channel.map(|stored| stored.outlet());
    let is_manual = outlet.is_some_and(Outlet::is_manual);
    let is_early = lost.state == State::Pending && lost.due_at > Some(now);
    let is_direct = match outlet {
        Some(outlet) => outlet.is_direct(),
        // Only Piggy has a time to send a post, and browsers bring back what is over only if Piggy had it.
        None => !lost.state.is_live() || (is_early && lost.check_at.is_some()),
    };
    let is_applied = sync::is_applied(conn, lost.request)?;
    let known = find(conn, lost.post, lost.channel)?;
    let choice = match &known {
        // The user publishes it by hand, so the server did not, and the browser knows what became of it. If the backup does
        // not have the channel, only the reminder says so. What is the same already must not change, because that could
        // hide from other browsers that a backup was restored.
        Some((_, known))
            if outlet.map_or(lost.reminder, Outlet::is_manual)
                && known.request == lost.request
                && known.state != State::Published
                && known.state != lost.state
                && !lost.state.is_open() =>
        {
            Choice::Replace
        }
        Some((_, known)) if is_direct => choose_direct(known, &lost, now, is_applied),
        // The server knows what became of a request that it remembers.
        _ if is_applied || !(is_direct || lost.state.is_live()) => Choice::Keep,
        Some((_, known)) => choose(known, &lost),
        None if read(conn, id)?.is_some() => Choice::Keep,
        None => Choice::Replace,
    };
    // The clock of the device counts if the browser only knows that it sent the request, and it can be
    // wrong. The earlier time is the safe one, because Piggy looks for posts from then on.
    let offset = match push.now {
        Some(now) if lost.remote_id.is_none() => (unix_now_ms() - now) / 1000,
        _ => 0,
    };
    let mut lost = Delivery {
        submitted_at: Some(lost.requested_at.saturating_add(offset.min(0))),
        key: Some(lost.key()),
        ..lost
    };
    let (id, known) = known.map_or((id, None), |(id, known)| (id, Some(known)));
    match choice {
        Choice::Keep => return Ok(()),
        // Piggy never looks there. The user says what became of the one that the server has.
        Choice::Look if is_manual => return Ok(()),
        Choice::Look => return doubt(conn, id, &lost.attempt()),
        Choice::Replace => {}
    }
    let took_slot = known.as_ref().is_some_and(Delivery::takes_slot);
    if let Some(mut known) = known {
        // After the backup was restored, the server can have sent this one, for example because it was due.
        let may_be_out = !is_manual && matches!(known.state, State::Submitting | State::Unknown);
        let own = (may_be_out && known.request != lost.request).then(|| known.attempt());
        for attempt in known.doubt.take().into_iter().chain(own) {
            lost.may_turn_up(attempt);
        }
        lost.draft = lost.draft.or_else(|| known.leave_draft());
    }
    if is_early && is_direct && outlet.is_none() {
        lost.is_gone(NO_ACCOUNT, None);
    }
    let delivery = match lost.state {
        State::Published | State::Failed | State::Canceled => lost,
        _ if is_manual => {
            lost.starts_over();
            lost
        }
        State::Pending if is_early && is_direct => Delivery {
            check_at: lost.due_at.filter(|_| lost.doubt.is_none()),
            ..lost
        },
        // Nobody has to look for it. But it could be published or gone by now.
        State::Scheduled if lost.remote_id.is_some() => Delivery {
            check_at: Some(now),
            ..lost
        },
        State::Unknown if lost.remote_id.is_some() => lost,
        _ if !lost.parts.is_empty() => {
            lost.has_stopped(
                "A backup was restored, so Piggy looks whether the next post arrived.",
                true,
                Some(now),
            );
            lost
        }
        _ => {
            lost.may_have_been_sent();
            Delivery {
                state: State::Unknown,
                error: Some(
                    "A backup was restored, so Piggy has to look what became of this post.".into(),
                ),
                retry_at: None,
                check_at: Some(now),
                ..lost
            }
        }
    };
    write(conn, id, &delivery)?;
    touch(conn, Entity::Delivery, id)?;
    // The backup can have alt texts of the AI that did not go out. After that, the user can have asked for one.
    if delivery.state.is_live()
        && delivery.state != State::Published
        && let Some(post) = post::read(conn, delivery.post)?
    {
        alt_text::freeze(conn, &post, &delivery.content.alt_texts().collect())?;
    }
    count_slot(conn, took_slot, &delivery)
}
