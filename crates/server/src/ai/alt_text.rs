//! Alt texts for images that come without one. What the user writes always wins, at any time.

use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
};
use rusqlite::{Connection, OptionalExtension, Params};
use serde::Deserialize;
use tracing::warn;

use super::{
    Ai, ask,
    prompt::{Image, Prompt},
    settings,
};
use crate::{
    delivery,
    http::{ApiError, App},
    id::Id,
    media::MediaDir,
    post::Post,
    sync::{Entity, touch},
    time::unix_now,
};

/// In bytes. The programs read the whole file.
const MAX_IMAGE: i64 = 50_000_000;
/// The programs need up to 10 bytes of memory for each.
const MAX_PIXELS: i64 = 64_000_000;
/// In UTF-16 code units, like the platforms count. The prompt asks for much less, and no platform has a lower
/// limit.
const MAX_ALT_TEXT: usize = 1_000;
/// In seconds. The post that has the image arrives right after it, and its text helps the AI.
const SETTLE: i64 = 4;
/// For the user, if they take the post back.
const TOO_LATE: &str = "The post was on its way before the AI had written an alt text.";

/// Call this in the transaction that stores an image, wherever it comes from.
pub fn expect(app: &App, conn: &Connection, id: Id) -> rusqlite::Result<()> {
    if app.ai.is_installed() && settings::read(conn)?.describe_images.unwrap_or(true) {
        conn.execute(
            "UPDATE media SET alt_source = 'pending', alt_due = ?2 WHERE id = ?1",
            (id, unix_now() + SETTLE),
        )?;
        // It gets to see the image, because it waits for the end of this transaction.
        app.ai.wake();
    }
    Ok(())
}

/// For a user who turned this off. What they asked for with the button stays.
pub fn expect_none(conn: &Connection) -> rusqlite::Result<usize> {
    let sql = "UPDATE media SET alt_source = 'none'
         WHERE alt_source = 'pending' AND alt_due > 0 RETURNING id";
    update(conn, sql, ())
}

/// Call this when a post goes out with these alt texts. From now on, the AI leaves it alone. Where the user did
/// not write an alt text, the image gets the one that goes out: the AI can have written another one after the
/// user pressed the button, and they would wonder what is different about the post.
pub fn freeze(conn: &Connection, post: &Post, sent: &HashMap<Id, String>) -> rusqlite::Result<()> {
    for id in post.media_ids() {
        let sql = "UPDATE media SET alt_text = coalesce(?2, alt_text),
                alt_source = CASE coalesce(?2, alt_text) WHEN '' THEN 'none' ELSE 'ai' END,
                alt_problem = CASE coalesce(?2, alt_text) WHEN '' THEN ?3 END
             WHERE id = ?1 AND alt_source != 'user' AND (alt_source = 'pending' OR alt_text != ?2)
             RETURNING id";
        update(conn, sql, (id, sent.get(&id), TOO_LATE))?;
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct Request {
    media: Id,
}

/// `POST /api/ai/alt-text`: writes the alt text of an image, or writes it again. The result arrives as a
/// change of the image, like that of a new image.
pub async fn request(
    State(app): State<Arc<App>>,
    body: Result<Json<Request>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    let Json(Request { media }) = body?;
    let waker = app.clone();
    let problem = app
        .write(move |conn| {
            if delivery::is_locked(conn, media)? {
                return Ok(Some("This post is on its way, so it cannot change now."));
            }
            let sql = "UPDATE media SET alt_source = 'pending', alt_due = 0, alt_problem = NULL
                 WHERE id = ?1 AND mime LIKE 'image/%' AND (alt_text = '' OR alt_source != 'user')
                 RETURNING id";
            let accepted = update(conn, sql, [media])?;
            // Here, because the user can close the page before the answer.
            waker.ai.wake();
            let is_refused = accepted == 0;
            Ok(is_refused.then_some(
                "This image is gone, or you wrote its alt text yourself in the meantime.",
            ))
        })
        .await?;
    match problem {
        Some(problem) => Err(ApiError::new(StatusCode::CONFLICT, problem)),
        None => Ok(StatusCode::NO_CONTENT),
    }
}

impl Ai {
    /// Makes [`work`] look for alt texts that are pending.
    pub fn wake(&self) {
        self.wake.notify_one();
    }
}

/// Writes alt texts when they are due. Starts with the first [`Ai::wake`], and never returns.
pub async fn work(app: &App) {
    let mut wait = Duration::MAX;
    loop {
        let _ = tokio::time::timeout(wait, app.ai.wake.notified()).await;
        wait = match write_pending(app).await {
            Ok(wait) => wait.unwrap_or(Duration::MAX),
            Err(error) => {
                warn!("cannot write alt texts: {error:#}");
                Duration::MAX
            }
        };
    }
}

/// Writes the alt texts that are due one by one, so that an edit that the user waits for gets its turn
/// after at most one of them. Returns how long it takes until another one is due.
pub async fn write_pending(app: &App) -> anyhow::Result<Option<Duration>> {
    while app.db.call(|conn| next(conn)).await?.is_some() {
        let turn = app.ai.turn().await;
        // Again, because the user can have written it in the meantime.
        let Some(image) = app.db.call(|conn| next(conn)).await? else {
            break;
        };
        let settings = app.db.call(|conn| settings::read(conn)).await?;
        let (id, seq) = (image.id, image.seq);
        let result = if image.is_too_late {
            Err((TOO_LATE.to_owned(), false))
        } else if image.size > MAX_IMAGE || image.pixels.is_none_or(|it| it > MAX_PIXELS) {
            let problem = "This image is too large for the AI, or it is damaged.";
            Err((problem.to_owned(), false))
        } else {
            let prompt = image.prompt(&app.media);
            let model = settings.model.as_deref().unwrap_or_default();
            let answer = ask(app, turn, model, &prompt).await;
            answer.map_err(|problem| (problem.text, problem.is_lasting))
        };
        app.write(move |conn| match result {
            Ok(_) if delivery::is_locked(conn, id)? => give_up(conn, Some(seq), TOO_LATE),
            Ok(text) => finish(conn, seq, &text),
            Err((problem, is_lasting)) => {
                // The user can have chosen another model for the others in the meantime.
                let is_for_all = is_lasting && settings::read(conn)?.model == settings.model;
                give_up(conn, (!is_for_all).then_some(seq), &problem)
            }
        })
        .await?;
    }
    let due: Option<i64> = app
        .db
        .call(|conn| {
            let sql = "SELECT min(alt_due) FROM media WHERE alt_source = 'pending'";
            conn.query_row(sql, (), |row| row.get(0))
        })
        .await?;
    Ok(due.map(|due| Duration::from_secs((due - unix_now()).try_into().unwrap_or(0))))
}

struct Pending {
    id: Id,
    /// Of the last change of the image. It is gone if there is a newer one: the user can write a text while
    /// the AI works, or ask for another one.
    seq: i64,
    mime: String,
    size: i64,
    /// `None` if the size is unknown, or too large for a number.
    pixels: Option<i64>,
    /// The text next to the image.
    post: Option<String>,
    /// The post is on its way, or it went out and the user did not ask for this. So the image came back with a
    /// backup, or another device added it to the post in the meantime.
    is_too_late: bool,
}

impl Pending {
    fn prompt(self, media: &MediaDir) -> Prompt {
        let image = Image {
            path: media.file(self.id),
            mime: self.mime,
        };
        Prompt::describe(image, self.post.as_deref())
    }
}

fn next(conn: &Connection) -> rusqlite::Result<Option<Pending>> {
    conn.query_row(
        "WITH segment AS (
            SELECT segment.value FROM post, json_each(segments) AS segment
            UNION ALL
            SELECT segment.value FROM post, json_each(variants) AS variant,
                json_each(variant.value, '$.segments') AS segment)
         SELECT id, change.seq, mime, size, width, height,
            (SELECT segment.value ->> 'text' FROM segment, json_each(segment.value, '$.media_ids') AS media_id
             WHERE media_id.value = media.id AND segment.value ->> 'text' != ''),
            alt_due
         FROM media JOIN change ON change.entity = 'media' AND change.row_id = media.id
         WHERE alt_source = 'pending' AND alt_due <= ?1 ORDER BY alt_due, id LIMIT 1",
        [unix_now()],
        |row| {
            let size: (Option<i64>, Option<i64>) = (row.get(4)?, row.get(5)?);
            let id = row.get(0)?;
            let is_asked_for = row.get::<_, i64>(7)? == 0;
            Ok(Pending {
                id,
                seq: row.get(1)?,
                mime: row.get(2)?,
                size: row.get(3)?,
                pixels: size.0.zip(size.1).and_then(|(w, h)| w.checked_mul(h)),
                post: row.get(6)?,
                is_too_late: delivery::is_locked(conn, id)?
                    || (!is_asked_for && delivery::is_published(conn, id)?),
            })
        },
    )
    .optional()
}

/// Stores the text for the image as it was at `seq`.
fn finish(conn: &Connection, seq: i64, text: &str) -> rusqlite::Result<usize> {
    let mut length = 0;
    let fits = |character: &char| {
        length += character.len_utf16();
        length <= MAX_ALT_TEXT
    };
    let text: String = text.chars().take_while(fits).collect();
    let sql = "UPDATE media SET alt_text = ?2, alt_source = 'ai', alt_problem = NULL
         WHERE id = (SELECT row_id FROM change WHERE seq = ?1) RETURNING id";
    update(conn, sql, (seq, text))
}

/// Notes why there is no text for the image as it was at `seq`, or for all that are pending.
fn give_up(conn: &Connection, seq: Option<i64>, problem: &str) -> rusqlite::Result<usize> {
    let sql = "UPDATE media SET alt_problem = ?2,
            alt_source = CASE alt_text WHEN '' THEN 'none' ELSE 'ai' END
         WHERE alt_source = 'pending'
            AND (?1 IS NULL OR id = (SELECT row_id FROM change WHERE seq = ?1)) RETURNING id";
    update(conn, sql, (seq, problem))
}

/// Runs an `UPDATE media … RETURNING id`, and returns how many images it changed.
fn update(conn: &Connection, sql: &str, params: impl Params) -> rusqlite::Result<usize> {
    let changed: Vec<Id> = conn
        .prepare(sql)?
        .query_map(params, |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in &changed {
        touch(conn, Entity::Media, *id)?;
    }
    Ok(changed.len())
}
