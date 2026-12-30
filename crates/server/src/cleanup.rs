//! Deletes what no browser can still need. docs/SYNC.md explains when that is.

use std::time::{Duration, Instant};

use rusqlite::{Connection, Params};
use tracing::warn;

use crate::{
    auth::lock,
    delivery,
    http::App,
    id::Id,
    media::{self, MediaDir},
    sync::{Entity, latest_seq, touch},
    time::unix_now,
};

const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// In seconds.
const KEEP_DELETED_POSTS: i64 = 30 * 24 * 60 * 60;

/// Runs at most once a day. Called when a browser is up to date, so that an idle server needs no timer.
pub async fn run_if_due(app: &App) {
    {
        let mut last = lock(&app.last_cleanup);
        if last.is_some_and(|last| last.elapsed() < INTERVAL) {
            return;
        }
        *last = Some(Instant::now());
    }
    // A stop can have interrupted it. Not at the start, for the same reason as the cleanup.
    app.ai.wake();
    let media = app.media.clone();
    if let Err(error) = app.write(move |conn| run(conn, &media)).await {
        warn!("cleanup failed: {error:#}");
    }
}

/// Call this in a transaction.
fn run(conn: &Connection, dir: &MediaDir) -> rusqlite::Result<()> {
    let now = unix_now();
    // Every signed-in browser has all changes up to here, and has no older one of its own to send.
    let horizon: i64 = conn.query_row(
        "SELECT coalesce(min(synced_seq), ?2) FROM session WHERE expires_at > ?1",
        (now, i64::MAX),
        |row| row.get(0),
    )?;

    let posts = ids(
        conn,
        "DELETE FROM post WHERE deleted_at < ?1 AND ?2 >=
            (SELECT seq FROM change WHERE entity = 'post' AND row_id = post.id)
         RETURNING id",
        (now - KEEP_DELETED_POSTS, horizon),
    )?;
    for post in posts {
        for delivery in delivery::ids_of_post(conn, post)? {
            conn.execute("DELETE FROM delivery WHERE id = ?1", [delivery])?;
            touch(conn, Entity::Delivery, delivery)?;
        }
        touch(conn, Entity::Post, post)?;
    }

    // `media::mark_used` takes the mark back when a post uses the file again. This does it for a delivery that a browser
    // brought back. A delivery can also become about its draft or an earlier attempt again.
    conn.execute(
        "UPDATE media SET unused_seq = iif(unused_seq IS NULL, ?1, NULL)
         WHERE (unused_seq IS NULL) = (id NOT IN
            (SELECT media_id.value FROM post, json_each(post.segments) AS segment,
                json_each(segment.value, '$.media_ids') AS media_id
             UNION ALL
             SELECT media_id.value FROM post, json_each(post.variants) AS variant,
                json_each(variant.value, '$.segments') AS segment,
                json_each(segment.value, '$.media_ids') AS media_id
             UNION ALL
             SELECT media.value ->> '$.id' FROM
                (SELECT content FROM delivery
                 UNION ALL SELECT draft -> '$.content' FROM delivery
                 UNION ALL SELECT doubt -> '$.content' FROM delivery) AS sent,
                json_each(sent.content, '$.segments') AS segment,
                json_each(segment.value, '$.media') AS media))",
        [latest_seq(conn)?],
    )?;
    let files = ids(
        conn,
        "SELECT id FROM media WHERE unused_seq <= ?1",
        [horizon],
    )?;
    for file in files {
        media::forget(conn, dir, file)?;
    }
    Ok(())
}

/// The ids that a statement returns.
fn ids(conn: &Connection, sql: &str, params: impl Params) -> rusqlite::Result<Vec<Id>> {
    conn.prepare(sql)?
        .query_map(params, |row| row.get(0))?
        .collect()
}
