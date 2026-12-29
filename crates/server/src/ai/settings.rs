//! What the user chose about the AI: synced rows that keep only what differs from the defaults, so that
//! the defaults can still get better.

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::alt_text;
use crate::{
    db::Json,
    id::Id,
    sync::{Entity, touch},
};

// In characters.
pub const MAX_PROMPT: usize = 5_000;
const MAX_LABEL: usize = 100;
const MAX_MODEL: usize = 200;

/// A button of the composer. The web app has the defaults: those of a missing field, and which buttons
/// there are without any row.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Action {
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt: Option<String>,
    /// Like `claude/sonnet`, or empty for the one from the settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    /// The buttons are sorted by this.
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<i64>,
    /// A default button that the user does not want.
    #[serde(skip_serializing_if = "Option::is_none")]
    removed: Option<bool>,
}

/// There is only one such row. Its id is made of zeros.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Like `claude/sonnet`, or empty for the one that fits best.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub describe_images: Option<bool>,
}

pub fn read_action(conn: &Connection, id: Id) -> rusqlite::Result<Option<Action>> {
    let action = conn
        .query_row("SELECT changes FROM ai_action WHERE id = ?1", [id], |row| {
            row.get::<_, Json<_>>(0)
        })
        .optional()?;
    Ok(action.map(|Json(action)| action))
}

/// Changes the fields that are set. Returns what to tell the user, if it was refused.
pub fn save_action(conn: &Connection, id: Id, new: Action) -> rusqlite::Result<Option<String>> {
    if is_too_long(&new.label, MAX_LABEL)
        || is_too_long(&new.prompt, MAX_PROMPT)
        || is_too_long(&new.model, MAX_MODEL)
    {
        return Ok(Some(format!(
            "An AI button can have at most {MAX_LABEL} characters in its name and {MAX_PROMPT} in its instruction."
        )));
    }
    let old = read_action(conn, id)?.unwrap_or_default();
    let action = Action {
        label: new.label.or(old.label),
        prompt: new.prompt.or(old.prompt),
        model: new.model.or(old.model),
        position: new.position.or(old.position),
        removed: new.removed.or(old.removed),
    };
    conn.execute(
        "INSERT OR REPLACE INTO ai_action (id, changes) VALUES (?1, ?2)",
        (id, Json(action)),
    )?;
    touch(conn, Entity::AiAction, id)?;
    Ok(None)
}

/// Removes a button of the user, or what the user changed about a default one.
pub fn reset_action(conn: &Connection, id: Id) -> rusqlite::Result<()> {
    if conn.execute("DELETE FROM ai_action WHERE id = ?1", [id])? > 0 {
        touch(conn, Entity::AiAction, id)?;
    }
    Ok(())
}

fn read_row(conn: &Connection) -> rusqlite::Result<Option<Settings>> {
    let settings = conn
        .query_row("SELECT changes FROM ai_settings", (), |row| {
            row.get::<_, Json<_>>(0)
        })
        .optional()?;
    Ok(settings.map(|Json(settings)| settings))
}

pub fn read(conn: &Connection) -> rusqlite::Result<Settings> {
    Ok(read_row(conn)?.unwrap_or_default())
}

/// What the browsers get.
pub fn read_synced(conn: &Connection, id: Id) -> rusqlite::Result<Option<Settings>> {
    if id == Id::NIL {
        read_row(conn)
    } else {
        Ok(None)
    }
}

/// Changes the fields that are set. Returns what to tell the user, if it was refused.
pub fn save(conn: &Connection, new: Settings) -> rusqlite::Result<Option<String>> {
    if is_too_long(&new.model, MAX_MODEL) {
        return Ok(Some("Piggy does not know this model.".into()));
    }
    let old = read(conn)?;
    let settings = Settings {
        model: new.model.or(old.model),
        describe_images: new.describe_images.or(old.describe_images),
    };
    conn.execute(
        "INSERT OR REPLACE INTO ai_settings (id, changes) VALUES (1, ?1)",
        [Json(settings)],
    )?;
    if new.describe_images == Some(false) {
        // Also of an image that arrived right before this.
        alt_text::expect_none(conn)?;
    }
    touch(conn, Entity::AiSettings, Id::NIL)?;
    Ok(None)
}

fn is_too_long(text: &Option<String>, limit: usize) -> bool {
    text.as_ref()
        .is_some_and(|text| text.chars().count() > limit)
}
