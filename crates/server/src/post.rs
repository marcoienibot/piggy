use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{
    auth::unix_now,
    db::Json,
    id::Id,
    media, merge,
    sync::{Entity, touch},
};

// Far above what the web app allows, so that a post that grew by a merge can still be edited.
const MAX_SEGMENTS: usize = 1_000;
const MAX_MEDIA: usize = 500;
/// In characters, for all texts of a post together. `sync::MAX_PUSH` has room for two such posts.
const MAX_TEXT: usize = 1_000_000;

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

/// Creates a post, edits it, or brings a deleted one back.
#[derive(Deserialize)]
pub struct SavePost {
    pub post: Id,
    /// What the edit started from.
    pub base: Vec<Segment>,
    pub segments: Vec<Segment>,
    /// What the user saw as the alt texts of the images that the edit removes.
    #[serde(default)]
    pub alt_texts: HashMap<Id, String>,
    /// Copies that the server may have lost, because a backup was restored.
    #[serde(default)]
    pub add_copies: Vec<ConflictCopy>,
    /// Copies that the user is done with.
    #[serde(default)]
    pub drop_copies: Vec<Id>,
}

#[derive(Deserialize)]
pub struct DeletePost {
    pub post: Id,
    /// What the user saw.
    pub segments: Vec<Segment>,
    /// The alt texts that the user saw.
    #[serde(default)]
    pub alt_texts: HashMap<Id, String>,
    /// The conflict copies that the user saw.
    #[serde(default)]
    pub copies: Vec<Id>,
}

impl Post {
    /// The text to use after an edit from `base` to `mine`. If that cannot be merged, it is `theirs`,
    /// and mine becomes a copy.
    pub fn merge_text(&mut self, of: Id, base: &str, theirs: &str, mine: &str) -> String {
        let is_copy = |copy: &ConflictCopy, text| copy.of == of && copy.text == text;
        // The browser goes on editing a text without knowing yet that it lost.
        let is_edit_of_copy =
            theirs != base && mine != base && self.copies.iter().any(|copy| is_copy(copy, base));
        if !is_edit_of_copy && let Some(merged) = merge::text(base, theirs, mine) {
            // The user can also type what a copy says.
            self.copies.retain(|copy| !is_copy(copy, &merged));
            return merged;
        }
        // The new copy gets a new id, even if there was one with the same text. So nobody can discard it
        // who only saw the old one.
        self.copies
            .retain(|copy| ![base, mine, theirs].iter().any(|text| is_copy(copy, text)));
        if mine != theirs {
            self.copies.push(ConflictCopy {
                id: Id::new(),
                of,
                text: mine.to_owned(),
            });
        }
        theirs.to_owned()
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
        "INSERT INTO post (id, segments, copies, deleted_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (id) DO UPDATE SET segments = ?2, copies = ?3, deleted_at = ?4",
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

/// Returns what to tell the user, if something was refused or left out.
pub fn save(conn: &Connection, edit: SavePost) -> rusqlite::Result<Option<String>> {
    let SavePost {
        post: id,
        mut base,
        segments: mine,
        ..
    } = edit;
    if let Some(problem) = problem(&mine) {
        return Ok(Some(problem));
    }
    let before = read(conn, id)?;
    let mut post = before.clone().unwrap_or_default();
    post.deleted_at = None;
    for copy in edit.add_copies {
        let mut copies = post.copies.iter();
        if !copies.any(|known| (known.of, &known.text) == (copy.of, &copy.text)) {
            post.copies.push(copy);
        }
    }
    post.copies
        .retain(|copy| !edit.drop_copies.contains(&copy.id));
    // An image with an unseen alt text counts as new, so that the edit does not remove it.
    let unseen = unseen_alt_texts(conn, &base, &edit.alt_texts)?;
    let is_mine = |media_id: &Id| mine.iter().any(|s| s.media_ids.contains(media_id));
    for segment in &mut base {
        segment
            .media_ids
            .retain(|id| is_mine(id) || !unseen.contains(id));
    }
    post.segments = match &before {
        Some(before) => {
            merge::segments(&base, &before.segments, &mine, |id, base, theirs, mine| {
                post.merge_text(id, base, theirs, mine)
            })
        }
        None => mine,
    };
    if let Some(problem) = problem(&post.segments) {
        return Ok(Some(problem));
    }
    let missing = drop_missing_media(conn, &mut post.segments)?;
    if before.as_ref() != Some(&post) {
        write(conn, id, &post)?;
    }
    Ok(missing.then(|| {
        "An image or video of this post is no longer on the server, so it was left out.".into()
    }))
}

/// Marks the post as deleted, unless it has something that the user did not see.
pub fn delete(conn: &Connection, seen: &DeletePost) -> rusqlite::Result<Option<String>> {
    let id = seen.post;
    let Some(mut post) = read(conn, id)?.filter(|post| post.deleted_at.is_none()) else {
        return Ok(None);
    };
    let saw = |segment: &Segment| match seen.segments.iter().find(|seen| seen.id == segment.id) {
        Some(seen) => {
            let mut media_ids = segment.media_ids.iter();
            segment.text == seen.text && media_ids.all(|id| seen.media_ids.contains(id))
        }
        None => segment.text.is_empty() && segment.media_ids.is_empty(),
    };
    let saw_copy = |copy: &ConflictCopy| seen.copies.contains(&copy.id);
    let saw_all = post.segments.iter().all(saw)
        && post.copies.iter().all(saw_copy)
        && unseen_alt_texts(conn, &post.segments, &seen.alt_texts)?.is_empty();
    if !saw_all {
        return Ok(Some(
            "This post was not deleted, because it was changed on another device.".into(),
        ));
    }
    post.deleted_at = Some(unix_now());
    write(conn, id, &post)?;
    Ok(None)
}

fn problem(segments: &[Segment]) -> Option<String> {
    let characters: usize = segments.iter().map(|s| s.text.chars().count()).sum();
    let mut ids = HashSet::new();
    if segments.is_empty() {
        Some("A post needs at least one part.".into())
    } else if segments.len() > MAX_SEGMENTS {
        Some(format!("A thread can have at most {MAX_SEGMENTS} posts."))
    } else if characters > MAX_TEXT {
        Some(format!("A post can have at most {MAX_TEXT} characters."))
    } else if segments.iter().any(|s| s.media_ids.len() > MAX_MEDIA) {
        Some(format!(
            "A post can have at most {MAX_MEDIA} images and videos."
        ))
    } else if !segments.iter().all(|s| ids.insert(s.id)) {
        Some("A thread cannot have the same post twice.".into())
    } else {
        None
    }
}

/// The images with an alt text that is not the one the user saw.
fn unseen_alt_texts(
    conn: &Connection,
    segments: &[Segment],
    seen: &HashMap<Id, String>,
) -> rusqlite::Result<HashSet<Id>> {
    let mut unseen = HashSet::new();
    for id in segments.iter().flat_map(|segment| &segment.media_ids) {
        let alt_text = media::read(conn, *id)?.map_or(String::new(), |media| media.alt_text);
        if !alt_text.is_empty() && seen.get(id) != Some(&alt_text) {
            unseen.insert(*id);
        }
    }
    Ok(unseen)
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
