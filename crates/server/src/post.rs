use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::{
    channel,
    db::Json,
    delivery,
    id::Id,
    media::{self, Media},
    merge,
    sync::{Entity, touch},
    time::unix_now,
};

// Far above what the web app allows, so that a post that grew by a merge can still be edited.
const MAX_SEGMENTS: usize = 1_000;
const MAX_MEDIA: usize = 500;
/// In characters, for all texts of a post together. `sync::MAX_PUSH` has room for two such posts.
const MAX_TEXT: usize = 1_000_000;
/// In bytes of JSON, for one channel.
const MAX_SETTINGS: usize = 100_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Post {
    pub segments: Vec<Segment>,
    pub copies: Vec<ConflictCopy>,
    /// Where the user wants to publish it.
    pub channels: Vec<Id>,
    /// By channel.
    pub variants: BTreeMap<Id, Variant>,
    /// The name of the first token with which an agent wrote in it. `None` if only the user did.
    pub origin: Option<String>,
    /// When the user or an agent last changed something in it, by the clock of the server. `None` if that was before
    /// Piggy kept it.
    pub edited_at: Option<i64>,
    pub deleted_at: Option<i64>,
}

/// What is different for one channel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Variant {
    /// `None` to follow the shared text. These segments have ids of their own.
    pub segments: Option<Vec<Segment>>,
    /// The way the service expects them.
    pub settings: Map<String, Value>,
    /// `None` for the default of the channel.
    pub reminder: Option<bool>,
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
    /// Only counts if the post has none. See [`Post::origin`].
    #[serde(default)]
    pub origin: Option<String>,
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
    /// The texts of single channels that the user saw.
    #[serde(default)]
    pub variants: HashMap<Id, Vec<Segment>>,
}

/// Selects the channels of a post. Brings a deleted post back.
#[derive(Deserialize)]
pub struct SaveChannels {
    pub post: Id,
    pub add: Vec<Id>,
    pub remove: Vec<Id>,
}

/// Edits the text of one channel, or goes back to the shared one.
#[derive(Deserialize)]
pub struct SaveVariant {
    pub post: Id,
    pub channel: Id,
    /// What the edit started from. `None` if the channel followed the shared text.
    pub base: Option<Vec<Segment>>,
    /// `None` to follow the shared text.
    pub segments: Option<Vec<Segment>>,
    /// See [`SavePost::alt_texts`].
    #[serde(default)]
    pub alt_texts: HashMap<Id, String>,
}

#[derive(Deserialize)]
pub struct SaveSettings {
    pub post: Id,
    pub channel: Id,
    /// Only what changed. `null` removes a setting.
    #[serde(default)]
    pub settings: Map<String, Value>,
    /// `None` if it did not change, and `Some(None)` for the default of the channel.
    #[serde(default, deserialize_with = "some")]
    pub reminder: Option<Option<bool>>,
}

/// Tells `null` from a field that is not there.
fn some<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Option<bool>>, D::Error> {
    Option::deserialize(deserializer).map(Some)
}

impl Post {
    /// The segments that a channel gets.
    pub fn segments_for(&self, channel: Id) -> &[Segment] {
        let variant = self.variants.get(&channel);
        let own = variant.and_then(|variant| variant.segments.as_deref());
        own.unwrap_or(&self.segments)
    }

    /// Everything that shows an image or video.
    pub fn all_segments(&self) -> impl Iterator<Item = &Segment> {
        let variants = self.variants.values();
        let own = variants.filter_map(|variant| variant.segments.as_ref());
        self.segments.iter().chain(own.flatten())
    }

    /// The images and videos of all texts. The same one can be there more than once.
    pub fn media_ids(&self) -> impl Iterator<Item = Id> {
        self.all_segments()
            .flat_map(|segment| &segment.media_ids)
            .copied()
    }

    /// Whether the post, or its text for a channel, shows the image or video.
    pub fn uses(&self, media: Id) -> bool {
        self.media_ids().any(|id| id == media)
    }

    pub fn note_edit(&mut self) {
        self.edited_at = Some(unix_now());
    }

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
        self.keep_copy(of, base, theirs, mine);
        theirs.to_owned()
    }

    /// Keeps `mine` as a copy, because it lost against `theirs`.
    fn keep_copy(&mut self, of: Id, base: &str, theirs: &str, mine: &str) {
        // The new copy gets a new id, even if there was one with the same text. So nobody can discard it
        // who only saw the old one.
        self.copies
            .retain(|copy| copy.of != of || ![base, mine, theirs].contains(&&*copy.text));
        if mine != theirs {
            self.copies.push(ConflictCopy {
                id: Id::new(),
                of,
                text: mine.to_owned(),
            });
        }
    }

    /// Merges an edit of segments that both sides have.
    fn merge_segments(
        &mut self,
        conn: &Connection,
        base: &mut [Segment],
        theirs: &[Segment],
        mine: &[Segment],
        alt_texts: &HashMap<Id, String>,
    ) -> rusqlite::Result<Vec<Segment>> {
        // An image with an unseen alt text counts as new, so that the edit does not remove it.
        let unseen = unseen_alt_texts(conn, base.iter(), alt_texts)?;
        let is_mine = |media_id: &Id| mine.iter().any(|s| s.media_ids.contains(media_id));
        for segment in base.iter_mut() {
            segment
                .media_ids
                .retain(|id| is_mine(id) || !unseen.contains(id));
        }
        Ok(merge::segments(
            base,
            theirs,
            mine,
            |id, base, theirs, mine| self.merge_text(id, base, theirs, mine),
        ))
    }

    /// The segment of a variant without the media that the shared post has too.
    fn without_shared(&self, segment: &Segment) -> Segment {
        let is_shared = |id: &Id| self.segments.iter().any(|s| s.media_ids.contains(id));
        let mut segment = segment.clone();
        segment.media_ids.retain(|id| !is_shared(id));
        segment
    }

    fn forget_empty_variant(&mut self, channel: Id) {
        if self.variants.get(&channel) == Some(&Variant::default()) {
            self.variants.remove(&channel);
        }
    }
}

pub fn read(conn: &Connection, id: Id) -> rusqlite::Result<Option<Post>> {
    conn.query_row(
        "SELECT segments, copies, channels, variants, origin, edited_at, deleted_at FROM post WHERE id = ?1",
        [id],
        |row| {
            Ok(Post {
                segments: row.get::<_, Json<_>>(0)?.0,
                copies: row.get::<_, Json<_>>(1)?.0,
                channels: row.get::<_, Json<_>>(2)?.0,
                variants: row.get::<_, Json<_>>(3)?.0,
                origin: row.get(4)?,
                edited_at: row.get(5)?,
                deleted_at: row.get(6)?,
            })
        },
    )
    .optional()
}

pub fn write(conn: &Connection, id: Id, post: &Post) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO post (id, segments, copies, channels, variants, deleted_at, origin, edited_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT (id) DO UPDATE
         SET segments = ?2, copies = ?3, channels = ?4, variants = ?5, deleted_at = ?6, origin = ?7, edited_at = ?8",
        (
            id,
            Json(&post.segments),
            Json(&post.copies),
            Json(&post.channels),
            Json(&post.variants),
            post.deleted_at,
            &post.origin,
            post.edited_at,
        ),
    )?;
    for media_id in post.media_ids() {
        media::mark_used(conn, media_id)?;
    }
    touch(conn, Entity::Post, id)
}

/// Writes what a change made of a post, if it did anything. To bring back a deleted post is no edit.
fn write_edit(
    conn: &Connection,
    id: Id,
    before: Option<Post>,
    mut post: Post,
) -> rusqlite::Result<()> {
    if before.as_ref() == Some(&post) {
        return Ok(());
    }
    let unchanged = Post {
        deleted_at: None,
        ..before.unwrap_or_default()
    };
    if post != unchanged {
        post.note_edit();
    }
    write(conn, id, &post)
}

/// Notes that an agent wrote in the post, so that the user reads it before they publish it.
pub fn set_origin(conn: &Connection, id: Id, agent: &str) -> rusqlite::Result<()> {
    let sql = "UPDATE post SET origin = ?2 WHERE id = ?1 AND origin IS NULL";
    if conn.execute(sql, (id, agent))? > 0 {
        touch(conn, Entity::Post, id)?;
    }
    Ok(())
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
    post.origin = post.origin.or(edit.origin);
    post.deleted_at = None;
    for copy in edit.add_copies {
        let mut copies = post.copies.iter();
        if !copies.any(|known| (known.of, &known.text) == (copy.of, &copy.text)) {
            post.copies.push(copy);
        }
    }
    post.copies
        .retain(|copy| !edit.drop_copies.contains(&copy.id));
    post.segments = match &before {
        Some(before) => {
            post.merge_segments(conn, &mut base, &before.segments, &mine, &edit.alt_texts)?
        }
        None => mine,
    };
    if let Some(problem) = problem(&post.segments) {
        return Ok(Some(problem));
    }
    let missing = drop_missing_media(conn, &mut post.segments)?;
    write_edit(conn, id, before, post)?;
    Ok(missing.then(left_out))
}

const LOST_FILES: &str = "Another device wrote a text for this channel at the same time. Your text was kept as a copy, but its images and videos were left out.";

fn left_out() -> String {
    "An image or video of this post is no longer on the server, so it was left out.".into()
}

/// Reads the post to change something besides its text, which also brings a deleted one back.
fn read_to_change(conn: &Connection, id: Id) -> rusqlite::Result<Result<(Post, Post), String>> {
    let Some(before) = read(conn, id)? else {
        return Ok(Err("This post is no longer on the server.".into()));
    };
    let post = Post {
        deleted_at: None,
        ..before.clone()
    };
    Ok(Ok((before, post)))
}

/// Returns what to tell the user, if something was refused or left out.
pub fn save_channels(conn: &Connection, edit: SaveChannels) -> rusqlite::Result<Option<String>> {
    let (before, mut post) = match read_to_change(conn, edit.post)? {
        Ok(posts) => posts,
        Err(problem) => return Ok(Some(problem)),
    };
    post.channels.retain(|id| !edit.remove.contains(id));
    let mut missing = false;
    for id in edit.add {
        if channel::read(conn, id)?.is_none() {
            missing = true;
        } else if !post.channels.contains(&id) {
            post.channels.push(id);
        }
    }
    write_edit(conn, edit.post, Some(before), post)?;
    Ok(missing.then(|| "A channel was left out, because it is not connected any more.".into()))
}

/// Returns what to tell the user, if something was refused or left out.
pub fn save_variant(conn: &Connection, edit: SaveVariant) -> rusqlite::Result<Option<String>> {
    let (before, mut post) = match read_to_change(conn, edit.post)? {
        Ok(posts) => posts,
        Err(problem) => return Ok(Some(problem)),
    };
    let theirs = post
        .variants
        .entry(edit.channel)
        .or_default()
        .segments
        .take();
    let mut error = None;
    let merged = match (theirs, edit.segments) {
        (None, None) => None,
        (Some(theirs), None) => {
            let base = edit.base.unwrap_or_default();
            let own: Vec<Segment> = theirs.iter().map(|s| before.without_shared(s)).collect();
            if saw_all(&base, &theirs) && unseen_alt_texts(conn, &own, &edit.alt_texts)?.is_empty()
            {
                None
            } else {
                error = Some(
                    "This text was kept, because it was changed on another device.".to_owned(),
                );
                Some(theirs)
            }
        }
        (theirs, Some(mine)) => {
            if let Some(problem) = problem(&mine) {
                return Ok(Some(problem));
            }
            let mut base = edit.base.unwrap_or_default();
            match theirs {
                // An edit wins over going back to the shared text.
                None if base == mine => None,
                None => Some(mine),
                Some(theirs) if base.iter().any(|s| theirs.iter().any(|t| t.id == s.id)) => {
                    Some(post.merge_segments(conn, &mut base, &theirs, &mine, &edit.alt_texts)?)
                }
                // Both began a text for this channel, and theirs is still blank.
                Some(theirs) if is_blank(&theirs) => Some(mine),
                // Both wrote their own text for this channel, and these have nothing in common.
                Some(theirs) => {
                    let is_theirs = |id| theirs.iter().any(|s| s.media_ids.contains(id));
                    let mut files = mine.iter().flat_map(|segment| &segment.media_ids);
                    if !files.all(is_theirs) {
                        error = Some(LOST_FILES.into());
                    }
                    post.keep_copy(
                        theirs[0].id,
                        &joined(&base),
                        &joined(&theirs),
                        &joined(&mine),
                    );
                    Some(theirs)
                }
            }
        }
    };
    if let Some(mut segments) = merged {
        if let Some(problem) = problem(&segments) {
            return Ok(Some(problem));
        }
        if drop_missing_media(conn, &mut segments)? {
            error = Some(left_out());
        }
        post.variants.entry(edit.channel).or_default().segments = Some(segments);
    }
    post.forget_empty_variant(edit.channel);
    write_edit(conn, edit.post, Some(before), post)?;
    Ok(error)
}

/// Returns what to tell the user, if it was refused.
pub fn save_settings(conn: &Connection, edit: SaveSettings) -> rusqlite::Result<Option<String>> {
    let (before, mut post) = match read_to_change(conn, edit.post)? {
        Ok(posts) => posts,
        Err(problem) => return Ok(Some(problem)),
    };
    let variant = post.variants.entry(edit.channel).or_default();
    for (key, value) in edit.settings {
        if value.is_null() {
            variant.settings.remove(&key);
        } else {
            variant.settings.insert(key, value);
        }
    }
    let size = serde_json::to_string(&variant.settings).map_or(0, |json| json.len());
    if size > MAX_SETTINGS {
        return Ok(Some("These settings are too long to be saved.".into()));
    }
    if let Some(reminder) = edit.reminder {
        variant.reminder = reminder;
    }
    post.forget_empty_variant(edit.channel);
    write_edit(conn, edit.post, Some(before), post)?;
    Ok(None)
}

fn is_blank(segments: &[Segment]) -> bool {
    segments
        .iter()
        .all(|segment| segment.text.is_empty() && segment.media_ids.is_empty())
}

/// The whole thread as one text.
fn joined(segments: &[Segment]) -> String {
    let texts: Vec<&str> = segments.iter().map(|segment| &*segment.text).collect();
    texts.join("\n\n")
}

/// Marks the post as deleted, unless it has something that the user did not see.
pub fn delete(conn: &Connection, seen: &DeletePost) -> rusqlite::Result<Option<String>> {
    let id = seen.post;
    let Some(mut post) = read(conn, id)?.filter(|post| post.deleted_at.is_none()) else {
        return Ok(None);
    };
    if delivery::is_open(conn, id)? {
        return Ok(Some(
            "This post is scheduled, so it was not deleted. Unschedule it first.".into(),
        ));
    }
    let saw_copy = |copy: &ConflictCopy| seen.copies.contains(&copy.id);
    let saw_variant = |(channel, variant): (&Id, &Variant)| {
        let seen = seen.variants.get(channel).map_or(&[][..], Vec::as_slice);
        saw_all(seen, variant.segments.as_deref().unwrap_or_default())
    };
    let saw_all = saw_all(&seen.segments, &post.segments)
        && post.variants.iter().all(saw_variant)
        && post.copies.iter().all(saw_copy)
        && unseen_alt_texts(conn, post.all_segments(), &seen.alt_texts)?.is_empty();
    if !saw_all {
        return Ok(Some(
            "This post was not deleted, because it was changed on another device.".into(),
        ));
    }
    post.deleted_at = Some(unix_now());
    write(conn, id, &post)?;
    Ok(None)
}

/// Whether there is nothing in `now` that was not in `seen`.
fn saw_all(seen: &[Segment], now: &[Segment]) -> bool {
    let saw = |segment: &Segment| match seen.iter().find(|seen| seen.id == segment.id) {
        Some(seen) => {
            let mut media_ids = segment.media_ids.iter();
            segment.text == seen.text && media_ids.all(|id| seen.media_ids.contains(id))
        }
        None => segment.text.is_empty() && segment.media_ids.is_empty(),
    };
    now.iter().all(saw)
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

/// The images with an alt text that another device wrote and the user did not see.
fn unseen_alt_texts<'a>(
    conn: &Connection,
    segments: impl IntoIterator<Item = &'a Segment>,
    seen: &HashMap<Id, String>,
) -> rusqlite::Result<HashSet<Id>> {
    let mut unseen = HashSet::new();
    for id in segments.into_iter().flat_map(|segment| &segment.media_ids) {
        let media = media::read(conn, *id)?.filter(Media::has_alt_text_of_user);
        if media.is_some_and(|media| seen.get(id) != Some(&media.alt_text)) {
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
