//! Drafts, as agents read and write them.
//!
//! A change goes through the same merge as one from a browser, with the version that the agent read as
//! the base. Call everything here inside [`crate::http::App::write`], so that a draft cannot go out between
//! the check and the change.

use std::collections::{BTreeMap, HashMap, HashSet};

use piggy_rules::Severity;
use rmcp::schemars::{self, JsonSchema};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::settings;
use crate::{
    channel::{self, Stored},
    db::Json,
    delivery::{self, Preview},
    id::Id,
    media::{self, Media},
    post::{self, Post, SaveChannels, SavePost, SaveSettings, SaveVariant, Segment, Variant},
    time::unix_now,
};

// The same limits as in the web app.
const MAX_POSTS: usize = 100;
const MAX_FILES: usize = 50;
/// In characters, for all posts of a thread together.
const MAX_TEXT: usize = 100_000;
/// In characters.
pub const MAX_ALT_TEXT: usize = 10_000;

/// In characters, for the list of drafts.
const EXCERPT: usize = 200;
const MAX_LIST: u32 = 50;

/// How long an agent can take to change what it read, in seconds.
const KEEP_SEEN: i64 = 7 * 24 * 60 * 60;
const MAX_SEEN: i64 = 200;

/// With so many texts that wait for the user, more of them do not help.
const MAX_COPIES: usize = 20;

/// The inner error is for the agent. It comes before anything is written.
pub type Answer<T> = rusqlite::Result<Result<T, String>>;

/// A draft as it should be.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Create {
    /// The text, followed by the rest of the thread. Most drafts have one post.
    posts: Vec<PostEdit>,
    /// Where the user can publish it. They can still change that.
    #[serde(default)]
    channels: Option<Vec<ChannelEdit>>,
}

/// Leave out what stays as it is.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Update {
    /// The id of the draft.
    draft: Id,
    /// The `version` that you read, or that your last change gave you. Each one works for one change. What the user changed since then is kept.
    version: Id,
    /// The whole thread in its new order. A post that is not in the list is removed. One that the user removed since then stays away.
    #[serde(default)]
    posts: Option<Vec<PostEdit>>,
    /// Channels to add, or to change something for. The others stay.
    #[serde(default)]
    channels: Option<Vec<ChannelEdit>>,
    /// The ids of channels to take out.
    #[serde(default)]
    remove_channels: Option<Vec<Id>>,
}

/// One post of a thread.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
struct PostEdit {
    /// The id of the post to change. Leave it out for a new post.
    #[serde(default)]
    id: Option<Id>,
    /// Plain text. No platform here shows Markdown.
    text: String,
    /// The files that the post shows, in order. Leave it out to keep them. `attach_file` adds new ones.
    #[serde(default)]
    files: Option<Vec<FileEdit>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
struct FileEdit {
    /// The id of a file that the draft has.
    id: Id,
    /// Describes an image to people who cannot see it. Leave it out to keep it.
    #[serde(default)]
    alt_text: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
struct ChannelEdit {
    /// The id of the channel, from `list_channels`.
    id: Id,
    /// A text of its own for this channel, as a whole thread, with files of its own. Leave it out to change nothing. A channel without a text of its own gets the posts of the draft, and an empty list goes back to that.
    #[serde(default)]
    posts: Option<Vec<PostEdit>>,
    /// The settings to change, see `get_channel_rules`. The others stay, and `null` removes one.
    #[serde(default)]
    settings: Option<Map<String, Value>>,
    /// `true`: the service only reminds the user, who then publishes the post by hand.
    #[serde(default)]
    reminder: Option<bool>,
}

#[derive(Serialize)]
pub struct Draft {
    id: Id,
    /// Where the user finds it.
    url: String,
    /// The base for changes. `None` if agents cannot change it.
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<Id>,
    /// Why agents cannot change it.
    #[serde(skip_serializing_if = "Option::is_none")]
    locked: Option<&'static str>,
    /// The first agent that worked on it. `None` if only the user did.
    agent: Option<String>,
    posts: Vec<PostView>,
    channels: Vec<ChannelView>,
    /// Texts that lost against another change of the same words. The user decides about them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    other_versions: Vec<OtherVersion>,
    /// What was refused or left out.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    notes: Vec<String>,
}

#[derive(Serialize)]
struct PostView {
    id: Id,
    text: String,
    files: Vec<FileView>,
}

#[derive(Serialize)]
struct FileView {
    id: Id,
    #[serde(flatten)]
    file: Media,
}

#[derive(Serialize)]
struct ChannelView {
    id: Id,
    #[serde(flatten)]
    name: Option<ChannelName>,
    /// If it has a text of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    posts: Option<Vec<PostView>>,
    #[serde(skip_serializing_if = "Map::is_empty")]
    settings: Map<String, Value>,
    reminder: bool,
    /// For each post of the thread.
    characters: Vec<Characters>,
    problems: Vec<Problem>,
}

#[derive(Serialize)]
pub struct ChannelName {
    pub name: String,
    pub platform: String,
}

impl From<&Stored> for ChannelName {
    fn from(Stored { channel, .. }: &Stored) -> Self {
        Self {
            name: channel.name.clone(),
            platform: channel.platform_name().to_owned(),
        }
    }
}

#[derive(Serialize)]
struct Characters {
    used: u32,
    limit: Option<u32>,
}

#[derive(Serialize)]
struct Problem {
    severity: Severity,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    post: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    setting: Option<String>,
}

#[derive(Serialize)]
struct OtherVersion {
    /// The post or file that the text is for.
    of: Id,
    text: String,
}

#[derive(Serialize)]
pub struct List {
    drafts: Vec<Summary>,
    /// Ask for more with this as `before`.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<i64>,
}

#[derive(Serialize)]
struct Summary {
    id: Id,
    url: String,
    agent: Option<String>,
    /// How the first post starts.
    text: String,
    posts: usize,
    channels: Vec<ChannelName>,
}

/// What an agent saw of a draft.
#[derive(Serialize, Deserialize)]
struct Seen {
    id: Id,
    /// Of the latest change of the post or its files. So a version never comes back, also if the draft has
    /// the same content again.
    seq: i64,
    post: Post,
    alt_texts: BTreeMap<Id, String>,
}

impl Seen {
    fn new(conn: &Connection, id: Id, post: Post) -> rusqlite::Result<Self> {
        let post = Post {
            // They are not merged, and there can be a lot of them.
            copies: vec![],
            ..post
        };
        let mut last_change = conn.prepare(
            "SELECT coalesce(max(seq), 0) FROM change WHERE entity = ?1 AND row_id = ?2",
        )?;
        let mut last_change =
            |entity: &str, id| last_change.query_row((entity, id), |row| row.get(0));
        let mut seq: i64 = last_change("post", id)?;
        let mut alt_texts = BTreeMap::new();
        for file in post.all_segments().flat_map(|segment| &segment.media_ids) {
            if let Some(media) = media::read(conn, *file)? {
                alt_texts.insert(*file, media.alt_text);
                seq = seq.max(last_change("media", *file)?);
            }
        }
        Ok(Self {
            id,
            seq,
            post,
            alt_texts,
        })
    }

    /// Returns the version. It is the same one until something changes.
    fn store(&self, conn: &Connection) -> rusqlite::Result<Id> {
        let data = serde_json::to_string(self).expect("drafts can be written as JSON");
        let version = Id::from_hash(&Sha256::digest(&data).into());
        let now = unix_now();
        conn.execute(
            "INSERT INTO seen_draft (version, data, seen_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (version) DO UPDATE SET seen_at = ?3",
            (version, data, now),
        )?;
        conn.execute(
            "DELETE FROM seen_draft WHERE seen_at < ?1 OR version NOT IN
                (SELECT version FROM seen_draft ORDER BY seen_at DESC, version = ?2 DESC LIMIT ?3)",
            (now - KEEP_SEEN, version, MAX_SEEN),
        )?;
        Ok(version)
    }

    fn read(conn: &Connection, version: Id) -> rusqlite::Result<Option<Self>> {
        let sql = "SELECT data FROM seen_draft WHERE version = ?1 AND seen_at >= ?2";
        let since = unix_now() - KEEP_SEEN;
        let data = conn.query_row(sql, (version, since), |row| row.get::<_, Json<Self>>(0));
        Ok(data.optional()?.map(|json| json.0))
    }

    fn own_segments(&self, channel: Id) -> Option<&Vec<Segment>> {
        self.post.variants.get(&channel)?.segments.as_ref()
    }

    /// What there is only for this channel.
    fn of_channel(&self, channel: Id) -> (Variant, Vec<Option<&String>>) {
        let files = self.own_segments(channel).into_iter().flatten();
        let files = files.flat_map(|segment| &segment.media_ids);
        let alt_texts = files.map(|file| self.alt_texts.get(file)).collect();
        let own = self.post.variants.get(&channel).cloned();
        (own.unwrap_or_default(), alt_texts)
    }
}

/// A post still has what the user wrote for a channel that they took out. Agents do not see that.
fn without_other_channels(mut post: Post) -> Post {
    let channels = &post.channels;
    post.variants
        .retain(|channel, _| channels.contains(channel));
    let mut copies = std::mem::take(&mut post.copies);
    copies.retain(|copy| {
        post.all_segments().any(|segment| segment.id == copy.of) || post.uses(copy.of)
    });
    Post { copies, ..post }
}

pub fn list(
    conn: &Connection,
    address: &str,
    limit: Option<u32>,
    before: Option<i64>,
) -> rusqlite::Result<List> {
    let limit = limit.unwrap_or(20).clamp(1, MAX_LIST);
    let found: Vec<(Id, i64)> = conn
        .prepare(&format!(
            "SELECT post.id, seq FROM post JOIN change ON entity = 'post' AND row_id = post.id
             WHERE deleted_at IS NULL AND seq < ?1 AND NOT {}
             ORDER BY seq DESC LIMIT ?2",
            delivery::MAY_BE_OUT
        ))?
        .query_map((before.unwrap_or(i64::MAX), limit), |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<Result<_, _>>()?;
    let is_full = found.len() == limit as usize;
    let next = found.last().map(|(_, seq)| *seq).filter(|_| is_full);
    let mut drafts = Vec::new();
    for (id, _) in found {
        let Some(post) = post::read(conn, id)? else {
            continue;
        };
        let mut channels = Vec::new();
        for channel in &post.channels {
            channels.extend(
                channel::read(conn, *channel)?
                    .as_ref()
                    .map(ChannelName::from),
            );
        }
        let text = post.segments.first().map_or("", |segment| &segment.text);
        drafts.push(Summary {
            id,
            url: url(address, id),
            agent: post.origin,
            text: text.chars().take(EXCERPT).collect(),
            posts: post.segments.len(),
            channels,
        });
    }
    Ok(List { drafts, next })
}

pub fn read(conn: &Connection, address: &str, id: Id) -> Answer<Draft> {
    let Some(post) = post::read(conn, id)? else {
        return Ok(Err(UNKNOWN.into()));
    };
    if post.deleted_at.is_some() {
        return Ok(Err(DELETED.into()));
    }
    let post = without_other_channels(post);
    let locked = delivery::may_be_out(conn, id)?.then_some(LOCKED);
    let files = |segments: &[Segment]| view(conn, segments);
    let mut channels = Vec::new();
    for channel in &post.channels {
        let own = post.variants.get(channel).cloned().unwrap_or_default();
        let stored = channel::read(conn, *channel)?;
        let (characters, problems, reminder) = match &stored {
            Some(stored) => check(conn, &post, *channel, stored)?,
            None => (
                vec![],
                vec![Problem::of_channel(Severity::Error, GONE.into())],
                false,
            ),
        };
        channels.push(ChannelView {
            id: *channel,
            name: stored.as_ref().map(ChannelName::from),
            posts: own.segments.as_deref().map(files).transpose()?,
            settings: own.settings,
            reminder,
            characters,
            problems,
        });
    }
    let posts = files(&post.segments)?;
    let copies = post.copies.iter().map(|copy| OtherVersion {
        of: copy.of,
        text: copy.text.clone(),
    });
    Ok(Ok(Draft {
        id,
        url: url(address, id),
        locked,
        agent: post.origin.clone(),
        posts,
        channels,
        other_versions: copies.collect(),
        notes: vec![],
        version: match locked {
            None => Some(Seen::new(conn, id, post)?.store(conn)?),
            Some(_) => None,
        },
    }))
}

pub fn create(conn: &Connection, address: &str, agent: &str, draft: Create) -> Answer<Draft> {
    let id = Id::new();
    let base = Seen {
        id,
        seq: 0,
        post: Post::default(),
        alt_texts: BTreeMap::new(),
    };
    let edit = Edit {
        posts: Some(draft.posts),
        channels: draft.channels.unwrap_or_default(),
        remove_channels: vec![],
    };
    merge(conn, address, agent, base, edit)
}

pub fn update(conn: &Connection, address: &str, agent: &str, update: Update) -> Answer<Draft> {
    if let Err(reason) = read_unlocked(conn, update.draft)? {
        return Ok(Err(reason));
    }
    let base = Seen::read(conn, update.version)?.filter(|seen| seen.id == update.draft);
    let Some(base) = base else {
        return Ok(Err(
            "Piggy does not know this version of the draft, or an agent changed it already. Read the draft again, then change that version."
                .into(),
        ));
    };
    let edit = Edit {
        posts: update.posts,
        channels: update.channels.unwrap_or_default(),
        remove_channels: update.remove_channels.unwrap_or_default(),
    };
    let draft = merge(conn, address, agent, base, edit)?;
    // An agent that did not get the answer tries again. That would add the same posts twice.
    if draft
        .as_ref()
        .is_ok_and(|draft| draft.version != Some(update.version))
    {
        conn.execute(
            "DELETE FROM seen_draft WHERE version = ?1",
            [update.version],
        )?;
    }
    Ok(draft)
}

/// The draft, unless agents have to leave it alone.
fn read_unlocked(conn: &Connection, id: Id) -> Answer<Post> {
    Ok(match post::read(conn, id)? {
        None => Err(UNKNOWN.into()),
        // Any change would bring it back.
        Some(post) if post.deleted_at.is_some() => Err(DELETED.into()),
        Some(_) if delivery::may_be_out(conn, id)? => Err(LOCKED.into()),
        Some(post) if post.copies.len() >= MAX_COPIES => Err(TOO_MANY_COPIES.into()),
        Some(post) => Ok(post),
    })
}

const UNKNOWN: &str = "There is no draft with this id. Call list_drafts.";
const DELETED: &str = "The user deleted this draft.";
const LOCKED: &str = "This post is scheduled, published, or may be on its way, so agents cannot change it any more. The user can open it in Piggy.";
const GONE: &str = "This channel is not connected any more.";
const TOO_MANY_COPIES: &str =
    "This draft has too many `other_versions`. The user has to choose between them in Piggy first.";

struct Edit {
    posts: Option<Vec<PostEdit>>,
    channels: Vec<ChannelEdit>,
    remove_channels: Vec<Id>,
}

/// A thread as an agent wants it.
struct Texts {
    segments: Vec<Segment>,
    alt_texts: Vec<AltText>,
}

/// One that an agent changed.
struct AltText {
    segment: Id,
    file: Id,
    text: String,
}

/// Merges what an agent changed since `base` with what the draft is now.
fn merge(conn: &Connection, address: &str, agent: &str, base: Seen, edit: Edit) -> Answer<Draft> {
    let id = base.id;
    // Everything that can be refused comes first.
    let texts = match edit.posts {
        Some(posts) if posts.is_empty() => {
            return Ok(Err("A draft needs at least one post.".into()));
        }
        posts => posts.map(|posts| to_texts(posts, &base.post.segments, &base)),
    };
    let texts = match texts.transpose() {
        Ok(texts) => texts,
        Err(problem) => return Ok(Err(problem)),
    };
    let mut channels: Vec<(Id, _, _, _)> = Vec::new();
    for ChannelEdit {
        id,
        posts,
        settings,
        reminder,
    } in edit.channels
    {
        let stored = channel::read(conn, id)?;
        let is_there = |stored: &Stored| stored.channel.state != channel::State::Gone;
        let Some(stored) = stored.filter(is_there) else {
            return Ok(Err(format!(
                "There is no channel with the id {id}. Call list_channels."
            )));
        };
        if channels.iter().any(|(known, ..)| *known == id) {
            return Ok(Err(format!("The channel {id} is there twice.")));
        }
        if edit.remove_channels.contains(&id) {
            return Ok(Err(format!(
                "The channel {id} is in `channels` and in `remove_channels`."
            )));
        }
        let mut settings = settings.unwrap_or_default();
        let seen = base.post.variants.get(&id);
        // What the agent only repeats is no change.
        settings.retain(|name, value| {
            let seen = seen.and_then(|seen| seen.settings.get(name));
            seen.unwrap_or(&Value::Null) != value
        });
        let seen = seen.map(|seen| &seen.settings);
        if let Err(problem) = settings::check(&stored.channel, seen, &settings) {
            return Ok(Err(problem));
        }
        let seen = base.own_segments(id).map_or(&[][..], Vec::as_slice);
        match posts.map(|posts| to_texts(posts, seen, &base)).transpose() {
            Ok(own) => channels.push((id, own, settings, reminder)),
            Err(problem) => return Ok(Err(problem)),
        }
    }
    let own_texts = channels.iter().filter_map(|(_, own, ..)| own.as_ref());
    let mut described = HashMap::new();
    for AltText { file, text, .. } in texts.iter().chain(own_texts).flat_map(|one| &one.alt_texts) {
        if described
            .insert(*file, text)
            .is_some_and(|other| other != text)
        {
            return Ok(Err(format!(
                "There are different alt texts for the file {file}. It has the same one everywhere."
            )));
        }
    }

    let before = post::read(conn, id)?.unwrap_or_default();
    let now = Seen::new(conn, id, without_other_channels(before.clone()))?;
    let mut notes = Vec::new();
    let mut alt_texts = Vec::new();
    let seen_alt_texts = || base.alt_texts.clone().into_iter().collect();
    let texts = texts.map(|texts| {
        without_removed(
            texts,
            &base.post.segments,
            &before.segments,
            &now.post,
            &mut notes,
        )
    });
    // Without any, the user replaced everything that the agent knows.
    if let Some(texts) = texts.filter(|texts| !texts.segments.is_empty()) {
        alt_texts.extend(texts.alt_texts);
        notes.extend(post::save(
            conn,
            SavePost {
                alt_texts: seen_alt_texts(),
                ..edit_of(id, base.post.segments.clone(), texts.segments)
            },
        )?);
    }
    // What the user did with a channel since then counts more.
    let had = |channel: &Id| base.post.channels.contains(channel);
    let add: Vec<Id> = channels.iter().map(|(id, ..)| *id).collect();
    let mut remove = edit.remove_channels;
    remove.retain(|channel| {
        if !had(channel) || !before.channels.contains(channel) {
            return false;
        }
        let is_same = base.of_channel(*channel) == now.of_channel(*channel);
        if !is_same {
            notes.push(format!(
                "The user changed something for the channel {channel} in the meantime, so it stays."
            ));
        }
        is_same
    });
    notes.extend(post::save_channels(
        conn,
        SaveChannels {
            post: id,
            add: add.into_iter().filter(|channel| !had(channel)).collect(),
            remove,
        },
    )?);
    for (channel, own, settings, reminder) in channels {
        if had(&channel) && !before.channels.contains(&channel) {
            notes.push(format!(
                "The user took the channel {channel} out in the meantime, so it stays out."
            ));
            continue;
        }
        let seen = base.own_segments(channel);
        let own = own.and_then(|own| match (seen, now.own_segments(channel)) {
            // Back to the posts of the draft.
            _ if own.segments.is_empty() => Some(own),
            (Some(_), None) => {
                notes.push(format!(
                    "The user removed the text of its own of the channel {channel} in the meantime, so it has the posts of the draft."
                ));
                None
            }
            (Some(seen), Some(own_now)) => {
                Some(without_removed(own, seen, own_now, &now.post, &mut notes))
                    .filter(|own| !own.segments.is_empty())
            }
            (None, _) => Some(without_removed(own, &[], &[], &now.post, &mut notes)),
        });
        if let Some(own) = own {
            alt_texts.extend(own.alt_texts);
            notes.extend(post::save_variant(
                conn,
                SaveVariant {
                    post: id,
                    channel,
                    base: seen.cloned(),
                    segments: Some(own.segments).filter(|own| !own.is_empty()),
                    alt_texts: seen_alt_texts(),
                },
            )?);
        }
        let seen = base.post.variants.get(&channel);
        let (settings, reminder) =
            without_changed(&before, channel, seen, settings, reminder, &mut notes);
        notes.extend(post::save_settings(
            conn,
            SaveSettings {
                post: id,
                channel,
                settings,
                reminder: reminder.map(Some),
            },
        )?);
    }
    for AltText { file, text, .. } in alt_texts {
        let seen = base.alt_texts.get(&file).map_or("", String::as_str);
        notes.extend(save_alt_text(conn, id, file, seen, &text)?);
    }

    let after = post::read(conn, id)?.unwrap_or_default();
    // A browser that goes on with a text that lost is done with the copy of it. An agent is not.
    let mut lost = before.copies.clone();
    lost.retain(|copy| !after.copies.contains(copy));
    if !lost.is_empty() {
        let segments = after.segments.clone();
        let edit = SavePost {
            add_copies: lost,
            ..edit_of(id, segments.clone(), segments)
        };
        notes.extend(post::save(conn, edit)?);
    }
    let is_new = |copy: &&post::ConflictCopy| !before.copies.contains(copy);
    if after.copies.iter().any(|copy| is_new(&copy)) {
        notes.push("The user changed the same words in the meantime. The draft has their text, and yours is in `other_versions`, where the user can choose it.".into());
    }
    finish(conn, address, agent, id, notes)
}

fn edit_of(post: Id, base: Vec<Segment>, segments: Vec<Segment>) -> SavePost {
    SavePost {
        post,
        base,
        segments,
        alt_texts: HashMap::new(),
        add_copies: vec![],
        drop_copies: vec![],
        origin: None,
    }
}

/// Returns what the agent should know, if the text was left out.
fn save_alt_text(
    conn: &Connection,
    post: Id,
    file: Id,
    seen: &str,
    text: &str,
) -> rusqlite::Result<Option<String>> {
    // The web app does not show one for a video, and Postiz would get it.
    if media::read(conn, file)?.is_some_and(|media| media.is_video()) {
        return Ok(Some(
            "Only images have an alt text, so the one of the video was left out.".into(),
        ));
    }
    // Another post can have the same image.
    if delivery::is_locked(conn, file)? || delivery::is_published(conn, file)? {
        return Ok(Some(
            "The image is also in a post that is scheduled or published, so its alt text stays."
                .into(),
        ));
    }
    media::save_alt_text(conn, file, post, seen, text)
}

/// Marks the draft as one that an agent worked on, and returns what it is now.
fn finish(
    conn: &Connection,
    address: &str,
    agent: &str,
    id: Id,
    notes: Vec<String>,
) -> Answer<Draft> {
    post::set_origin(conn, id, agent)?;
    let draft = read(conn, address, id)?;
    Ok(draft.map(|draft| Draft { notes, ..draft }))
}

/// Leaves out the posts and files that the user removed after the agent read them. A browser would bring
/// them back, because there it is the user who changed them. `seen` and `now` are the same text of `draft`.
fn without_removed(
    mut texts: Texts,
    seen: &[Segment],
    now: &[Segment],
    draft: &Post,
    notes: &mut Vec<String>,
) -> Texts {
    texts.segments.retain(|segment| {
        let is_in = |segments: &[Segment]| segments.iter().any(|other| other.id == segment.id);
        let is_removed = is_in(seen) && !is_in(now);
        if is_removed && !seen.contains(segment) {
            notes.push(format!(
                "The user removed the post {} in the meantime, so it stays away.",
                segment.id
            ));
        }
        !is_removed
    });
    for segment in &mut texts.segments {
        let was_here = seen.iter().find(|other| other.id == segment.id);
        segment.media_ids.retain(|file| {
            let is_in =
                |segments: &[Segment]| segments.iter().any(|one| one.media_ids.contains(file));
            let is_removed = !draft.uses(*file) || (is_in(seen) && !is_in(now));
            if is_removed && !was_here.is_some_and(|before| before.media_ids.contains(file)) {
                notes.push(format!(
                    "The user removed the file {file} in the meantime, so it stays away."
                ));
            }
            !is_removed
        });
    }
    let segments = &texts.segments;
    texts.alt_texts.retain(|AltText { segment, file, .. }| {
        let mut segments = segments.iter();
        segments.any(|one| one.id == *segment && one.media_ids.contains(file))
    });
    texts
}

/// Leaves out the settings that the user changed after the agent read them.
fn without_changed(
    now: &Post,
    channel: Id,
    seen: Option<&Variant>,
    mut settings: Map<String, Value>,
    mut reminder: Option<bool>,
    notes: &mut Vec<String>,
) -> (Map<String, Value>, Option<bool>) {
    let none = Variant::default();
    let now = now.variants.get(&channel).unwrap_or(&none);
    let seen = seen.unwrap_or(&none);
    let mut keep = |name: &str| {
        notes.push(format!(
            "The draft has `{name}` the way that the user wants it, so it stays."
        ));
    };
    settings.retain(|name, _| {
        let is_changed = now.settings.get(name) != seen.settings.get(name);
        if is_changed {
            keep(name);
        }
        !is_changed
    });
    if reminder.is_some() && now.reminder != seen.reminder {
        keep("reminder");
        reminder = None;
    }
    (settings, reminder)
}

/// Checks the posts of a thread. `seen` is what the agent read of it.
fn to_texts(posts: Vec<PostEdit>, seen: &[Segment], base: &Seen) -> Result<Texts, String> {
    if posts.len() > MAX_POSTS {
        return Err(format!("A thread can have at most {MAX_POSTS} posts."));
    }
    let characters: usize = posts.iter().map(|post| post.text.chars().count()).sum();
    if characters > MAX_TEXT {
        return Err(format!("A draft can have at most {MAX_TEXT} characters."));
    }
    let mut ids = HashSet::new();
    let mut alt_texts = Vec::new();
    let mut segments = Vec::new();
    for PostEdit { id, text, files } in posts {
        let segment = id.unwrap_or_else(Id::new);
        let known = id.map(|id| {
            let known = seen.iter().find(|segment| segment.id == id);
            known.filter(|_| ids.insert(id)).ok_or_else(|| {
                format!("There is no post with the id {id} in this text, or it is there twice. Leave out the id for a new post.")
            })
        });
        let known = known.transpose()?;
        let media_ids = match files {
            None => known.map_or(vec![], |segment| segment.media_ids.clone()),
            Some(files) => {
                let mut media_ids = Vec::new();
                for FileEdit { id: file, alt_text } in files {
                    let seen = base.alt_texts.get(&file);
                    if seen.is_none() || media_ids.contains(&file) {
                        return Err(format!(
                            "There is no file with the id {file} in this draft, or it is there twice. Call attach_file to add a file."
                        ));
                    }
                    if let Some(text) = alt_text.filter(|text| Some(text) != seen) {
                        check_alt_text(&text)?;
                        alt_texts.push(AltText {
                            segment,
                            file,
                            text,
                        });
                    }
                    media_ids.push(file);
                }
                if media_ids.len() > MAX_FILES {
                    return Err(TOO_MANY_FILES.into());
                }
                media_ids
            }
        };
        segments.push(Segment {
            id: segment,
            text: text.replace("\r\n", "\n"),
            media_ids,
        });
    }
    Ok(Texts {
        segments,
        alt_texts,
    })
}

const TOO_MANY_FILES: &str = "A post can have at most 50 files.";

pub fn check_alt_text(alt_text: &str) -> Result<(), String> {
    if alt_text.chars().count() > MAX_ALT_TEXT {
        return Err(format!(
            "An alt text can have at most {MAX_ALT_TEXT} characters."
        ));
    }
    Ok(())
}

/// The posts that a new file goes to: the ones that the agent names, or the first one of every text.
pub fn targets(conn: &Connection, id: Id, wanted: Option<Vec<Id>>) -> Answer<Vec<Id>> {
    let post = match read_unlocked(conn, id)? {
        Ok(post) => without_other_channels(post),
        Err(reason) => return Ok(Err(reason)),
    };
    let targets = wanted.unwrap_or_else(|| {
        let own = post
            .variants
            .values()
            .filter_map(|own| own.segments.as_ref());
        let texts = [&post.segments].into_iter().chain(own);
        texts.filter_map(|text| Some(text.first()?.id)).collect()
    });
    for target in &targets {
        let Some(segment) = post.all_segments().find(|segment| segment.id == *target) else {
            return Ok(Err(format!(
                "There is no post with the id {target} in this draft."
            )));
        };
        if segment.media_ids.len() >= MAX_FILES {
            return Ok(Err(TOO_MANY_FILES.into()));
        }
    }
    if targets.is_empty() {
        return Ok(Err("Name at least one post for the file.".into()));
    }
    Ok(Ok(targets))
}

/// Adds a file that is stored to these posts, which [`targets`] checked in the same transaction.
pub fn attach(
    conn: &Connection,
    address: &str,
    agent: &str,
    id: Id,
    targets: &[Id],
    file: Id,
    alt_text: Option<&str>,
) -> Answer<Draft> {
    let post = post::read(conn, id)?.unwrap_or_default();
    let with_file = |segments: &[Segment]| {
        let mut segments = segments.to_vec();
        for segment in &mut segments {
            if targets.contains(&segment.id) && !segment.media_ids.contains(&file) {
                segment.media_ids.push(file);
            }
        }
        segments
    };
    let mut notes = Vec::new();
    let segments = with_file(&post.segments);
    notes.extend(post::save(conn, edit_of(id, post.segments, segments))?);
    for (channel, own) in post.variants {
        if let Some(own) = own.segments {
            notes.extend(post::save_variant(
                conn,
                SaveVariant {
                    post: id,
                    channel,
                    segments: Some(with_file(&own)),
                    base: Some(own),
                    alt_texts: Default::default(),
                },
            )?);
        }
    }
    if let Some(alt_text) = alt_text {
        notes.extend(save_alt_text(conn, id, file, "", alt_text)?);
    }
    finish(conn, address, agent, id, notes)
}

impl Problem {
    fn of_channel(severity: Severity, message: String) -> Self {
        Self {
            severity,
            message,
            post: None,
            file: None,
            setting: None,
        }
    }
}

/// What the web app would say about the draft on this channel.
fn check(
    conn: &Connection,
    post: &Post,
    id: Id,
    Stored { channel, .. }: &Stored,
) -> rusqlite::Result<(Vec<Characters>, Vec<Problem>, bool)> {
    let Preview {
        content,
        reminder,
        report,
    } = delivery::preview(conn, post, id, channel)?;
    let counts = report.counts.iter().map(|count| Characters {
        used: count.used,
        limit: count.limit,
    });
    let found = report.problems.into_iter().map(|problem| {
        let segment = problem
            .segment
            .and_then(|index| content.segments.get(index));
        let file = segment.zip(problem.media);
        Problem {
            severity: problem.severity,
            message: problem.message,
            post: segment.map(|segment| segment.id),
            file: file.and_then(|(segment, index)| Some(segment.media.get(index)?.id)),
            setting: problem.setting,
        }
    });
    let of_channel = match (channel.not_ready(), &channel.note) {
        (Some(message), _) => Some(Problem::of_channel(Severity::Error, message)),
        (None, note) => note
            .clone()
            .map(|note| Problem::of_channel(Severity::Warning, note)),
    };
    Ok((
        counts.collect(),
        of_channel.into_iter().chain(found).collect(),
        reminder,
    ))
}

fn view(conn: &Connection, segments: &[Segment]) -> rusqlite::Result<Vec<PostView>> {
    let mut posts = Vec::new();
    for segment in segments {
        let mut files = Vec::new();
        for id in &segment.media_ids {
            files.extend(media::read(conn, *id)?.map(|file| FileView { id: *id, file }));
        }
        posts.push(PostView {
            id: segment.id,
            text: segment.text.clone(),
            files,
        });
    }
    Ok(posts)
}

fn url(address: &str, id: Id) -> String {
    format!("{address}/drafts/{id}")
}
