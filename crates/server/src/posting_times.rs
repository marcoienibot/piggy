//! When the user usually posts: one synced row. The browsers find the next free time with it.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{
    db::Json,
    id::Id,
    sync::{Entity, touch},
};

const MAX_TIMES: usize = 50;

/// By the time on the clock of the user, like `09:00`: the weekdays, from 1 for Monday to 7 for Sunday.
type Times = BTreeMap<String, BTreeSet<u8>>;

/// There is only one such row. Its id is [`Id::POSTING_TIMES`].
#[derive(Serialize)]
pub struct PostingTimes {
    times: Times,
}

/// Names only what the user changed, so that two devices can change different days.
#[derive(Deserialize)]
pub struct SavePostingTimes {
    #[serde(default)]
    add: Times,
    #[serde(default)]
    remove: Times,
}

fn read_times(conn: &Connection) -> rusqlite::Result<Option<Times>> {
    let times = conn
        .query_row("SELECT times FROM posting_times", (), |row| {
            row.get::<_, Json<_>>(0)
        })
        .optional()?;
    Ok(times.map(|Json(times)| times))
}

/// What the browsers get.
pub fn read(conn: &Connection, id: Id) -> rusqlite::Result<Option<PostingTimes>> {
    if id != Id::POSTING_TIMES {
        return Ok(None);
    }
    Ok(read_times(conn)?.map(|times| PostingTimes { times }))
}

/// Returns what to tell the user, if it was refused.
pub fn save(conn: &Connection, change: SavePostingTimes) -> rusqlite::Result<Option<String>> {
    let SavePostingTimes { add, remove } = change;
    if !add.iter().chain(&remove).all(is_valid) {
        return Ok(Some(
            "A posting time needs a time from 00:00 to 23:59 and days of the week.".into(),
        ));
    }
    let mut times = read_times(conn)?.unwrap_or_default();
    for (time, days) in remove {
        if let Some(left) = times.get_mut(&time) {
            left.retain(|day| !days.contains(day));
        }
    }
    for (time, days) in add {
        times.entry(time).or_default().extend(days);
    }
    times.retain(|_, days| !days.is_empty());
    if times.len() > MAX_TIMES {
        return Ok(Some(format!(
            "You can have at most {MAX_TIMES} posting times."
        )));
    }
    conn.execute(
        "INSERT OR REPLACE INTO posting_times (id, times) VALUES (1, ?1)",
        [Json(times)],
    )?;
    touch(conn, Entity::PostingTimes, Id::POSTING_TIMES)?;
    Ok(None)
}

fn is_valid((time, days): (&String, &BTreeSet<u8>)) -> bool {
    let is_time = match time.as_bytes() {
        [a, b, b':', c, d] => {
            [a, b, c, d].iter().all(|digit| digit.is_ascii_digit())
                && time[..2] < *"24"
                && time[3..] < *"60"
        }
        _ => false,
    };
    is_time && days.iter().all(|day| (1..=7).contains(day))
}
