//! Deletes what no browser can still need. docs/SYNC.md explains when that is.

use std::time::{Duration, Instant};

use rusqlite::{Connection, Params};
use tracing::warn;

use crate::{
    auth::{lock, unix_now},
    http::App,
    id::Id,
    media::MediaDir,
    sync::{Entity, latest_seq, touch},
};

const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// In seconds.
const KEEP_DELETED_POSTS: i64 = 30 * 24 * 60 * 60;

/// Runs at most once a day. Called when a browser syncs, so that an idle server does not need a timer.
pub async fn run_if_due(app: &App) {
    {
        let mut last = lock(&app.last_cleanup);
        if last.elapsed() < INTERVAL {
            return;
        }
        *last = Instant::now();
    }
    let media = app.media.clone();
    match app.db.call(move |conn| run(conn, &media)).await {
        Ok(seq) => app.announce(seq),
        Err(error) => warn!("cleanup failed: {error:#}"),
    }
}

/// Returns the latest seq.
pub fn run(conn: &mut Connection, media: &MediaDir) -> rusqlite::Result<i64> {
    let now = unix_now();
    let transaction = conn.transaction()?;
    // Every signed-in browser has all changes up to here, and has no older one of its own to send.
    let horizon: i64 = transaction.query_row(
        "SELECT coalesce(min(synced_seq), ?2) FROM session WHERE expires_at > ?1",
        (now, i64::MAX),
        |row| row.get(0),
    )?;

    transaction.execute("DELETE FROM mutation WHERE seq < ?1", [horizon])?;

    let posts = delete(
        &transaction,
        "DELETE FROM post WHERE deleted_at < ?1 AND ?2 >=
            (SELECT seq FROM change WHERE entity = 'post' AND row_id = post.id)
         RETURNING id",
        (now - KEEP_DELETED_POSTS, horizon),
    )?;
    for post in posts {
        touch(&transaction, Entity::Post, post)?;
    }

    // `media::mark_used` takes this back when a post uses the file again.
    transaction.execute(
        "UPDATE media SET unused_seq = ?1 WHERE unused_seq IS NULL AND id NOT IN
            (SELECT media_id.value FROM post, json_each(post.segments) AS segment,
                json_each(segment.value, '$.media_ids') AS media_id)",
        [latest_seq(&transaction)?],
    )?;
    let files = delete(
        &transaction,
        "DELETE FROM media WHERE unused_seq <= ?1 RETURNING id",
        [horizon],
    )?;
    for file in files {
        touch(&transaction, Entity::Media, file)?;
        // Before the commit: after a crash in between, the next cleanup finds the row again.
        if let Err(error) = media.remove(file) {
            warn!("cannot delete the file {file}: {error}");
        }
    }

    let seq = latest_seq(&transaction)?;
    transaction.commit()?;
    Ok(seq)
}

/// Runs a `DELETE … RETURNING id`.
fn delete(conn: &Connection, sql: &str, params: impl Params) -> rusqlite::Result<Vec<Id>> {
    conn.prepare(sql)?
        .query_map(params, |row| row.get(0))?
        .collect()
}
