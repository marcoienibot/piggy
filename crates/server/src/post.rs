use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{
    auth::unix_now,
    db::Json,
    id::Id,
    media, merge,
    sync::{Entity, touch},
};

const MAX_SEGMENTS: usize = 100;
const MAX_MEDIA: usize = 50;
/// In characters. The longest limit of any network is about 63,000.
pub const MAX_TEXT: usize = 100_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Post {
    pub segments: Vec<Segment>,
    pub copies: Vec<ConflictCopy>,
    pub deleted_at: Option<i64>,
}

/// One post of a thread.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub id: Id,
    pub text: String,
    pub media_ids: Vec<Id>,
}

/// A text that lost against a change of the same words.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConflictCopy {
    pub id: Id,
    /// The segment or image that the text belongs to.
    pub of: Id,
    pub text: String,
}

impl Post {
    /// The text to use after an edit from `base` to `mine`. If that cannot be merged, it is `theirs`,
    /// and mine becomes a copy.
    pub fn merge_text(&mut self, of: Id, base: &str, theirs: &str, mine: &str) -> String {
        if theirs != base && mine != base {
            let mut copies = self.copies.iter_mut();
            if let Some(copy) = copies.find(|copy| copy.of == of && copy.text == base) {
                // The browser goes on editing a text without knowing yet that it lost.
                copy.text = mine.to_owned();
                return theirs.to_owned();
            }
        }
        merge::text(base, theirs, mine).unwrap_or_else(|| {
            self.copies.push(ConflictCopy {
                id: Id::new(),
                of,
                text: mine.to_owned(),
            });
            theirs.to_owned()
        })
    }
}

pub fn read(conn: &Connection, id: Id) -> rusqlite::Result<Option<Post>> {
    conn.query_row(
        "SELECT segments, copies, deleted_at FROM post WHERE id = ?1",
        [id],
        |row| {
            Ok(Post {
                segments: row.get::<_, Json<_>>(0)?.0,
                copies: row.get::<_, Json<_>>(1)?.0,
                deleted_at: row.get(2)?,
            })
        },
    )
    .optional()
}

pub fn write(conn: &Connection, id: Id, post: &Post) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO post (id, segments, copies, deleted_at) VALUES (?1, ?2, ?3, ?4)",
        (
            id,
            Json(&post.segments),
            Json(&post.copies),
            post.deleted_at,
        ),
    )?;
    for media_id in post.segments.iter().flat_map(|segment| &segment.media_ids) {
        media::mark_used(conn, *media_id)?;
    }
    touch(conn, Entity::Post, id)
}

/// Creates the post, or merges an edit that started from `base` into it. Returns what to tell the
/// user, if something was refused or left out.
pub fn save(
    conn: &Connection,
    id: Id,
    base: &[Segment],
    mine: Vec<Segment>,
    drop_copies: &[Id],
) -> rusqlite::Result<Option<String>> {
    if let Some(problem) = problem(&mine) {
        return Ok(Some(problem));
    }
    let before = read(conn, id)?;
    let mut post = before.clone().unwrap_or_default();
    post.deleted_at = None;
    post.copies.retain(|copy| !drop_copies.contains(&copy.id));
    post.segments = match &before {
        Some(before) => merge::segments(base, &before.segments, &mine, |id, base, theirs, mine| {
            post.merge_text(id, base, theirs, mine)
        }),
        None => mine,
    };
    let missing = drop_missing_media(conn, &mut post.segments)?;
    if before.as_ref() != Some(&post) {
        write(conn, id, &post)?;
    }
    Ok(missing.then(|| {
        "An image or video of this post is no longer on the server, so it was left out.".into()
    }))
}

/// Marks the post as deleted, unless its texts are not the ones the user saw.
pub fn delete(conn: &Connection, id: Id, seen: &[Segment]) -> rusqlite::Result<Option<String>> {
    let Some(mut post) = read(conn, id)?.filter(|post| post.deleted_at.is_none()) else {
        return Ok(None);
    };
    let saw = |segment: &Segment| {
        let mut seen = seen.iter();
        segment.text.is_empty() || seen.any(|s| s.id == segment.id && s.text == segment.text)
    };
    if !post.segments.iter().all(saw) {
        return Ok(Some(
            "This post was not deleted, because its text was changed on another device.".into(),
        ));
    }
    post.deleted_at = Some(unix_now());
    write(conn, id, &post)?;
    Ok(None)
}

fn problem(segments: &[Segment]) -> Option<String> {
    let characters = |segment: &Segment| segment.text.chars().count();
    if segments.is_empty() {
        Some("A post needs at least one part.".into())
    } else if segments.len() > MAX_SEGMENTS {
        Some(format!("A thread can have at most {MAX_SEGMENTS} posts."))
    } else if segments.iter().any(|s| characters(s) > MAX_TEXT) {
        Some(format!("A text can have at most {MAX_TEXT} characters."))
    } else if segments.iter().any(|s| s.media_ids.len() > MAX_MEDIA) {
        Some(format!(
            "A post can have at most {MAX_MEDIA} images and videos."
        ))
    } else {
        None
    }
}

/// Returns whether there was something to drop.
fn drop_missing_media(conn: &Connection, segments: &mut [Segment]) -> rusqlite::Result<bool> {
    let mut missing = HashSet::new();
    for id in segments.iter().flat_map(|segment| &segment.media_ids) {
        if media::read(conn, *id)?.is_none() {
            missing.insert(*id);
        }
    }
    for segment in segments {
        segment.media_ids.retain(|id| !missing.contains(id));
    }
    Ok(!missing.is_empty())
}
