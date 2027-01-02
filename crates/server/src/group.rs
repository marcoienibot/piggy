//! Groups of channels, for example those of the user and those of a page. A channel can be in several of them, or in none.

use std::collections::BTreeSet;

use piggy_rules::is_same_name;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::{
    db::Json,
    id::Id,
    sync::{Entity, touch},
};

/// In characters.
const MAX_NAME: usize = 100;

#[derive(Default, Serialize)]
pub struct Group {
    name: String,
    /// Also those that are gone. They have the same id when the user connects them again.
    channels: BTreeSet<Id>,
}

/// Adds a group, or changes what is set.
#[derive(Deserialize)]
pub struct SaveGroup {
    pub group: Id,
    /// Otherwise, a change of a group that was removed in the meantime would bring back only a part of it.
    #[serde(default)]
    is_new: bool,
    #[serde(default)]
    name: Option<String>,
    /// Only what changed, so that two devices can change different channels.
    #[serde(default)]
    add: Vec<Id>,
    #[serde(default)]
    remove: Vec<Id>,
}

pub fn read(conn: &Connection, id: Id) -> rusqlite::Result<Option<Group>> {
    let sql = "SELECT name, channels FROM channel_group WHERE id = ?1";
    conn.query_row(sql, [id], |row| {
        Ok(Group {
            name: row.get(0)?,
            channels: row.get::<_, Json<_>>(1)?.0,
        })
    })
    .optional()
}

/// Returns what to tell the user, if it was refused.
pub fn save(conn: &Connection, edit: SaveGroup) -> rusqlite::Result<Option<String>> {
    let old = read(conn, edit.group)?;
    if old.is_none() && !edit.is_new {
        return Ok(Some("This group was removed on another device.".into()));
    }
    let Group { name, mut channels } = old.unwrap_or_default();
    let name = edit.name.unwrap_or(name);
    let name = name.trim();
    let is_too_long = name.chars().count() > MAX_NAME;
    if name.is_empty() || is_too_long || name.contains(char::is_control) {
        return Ok(Some(format!(
            "A group needs a name with at most {MAX_NAME} characters, in one line."
        )));
    }
    if is_taken(conn, edit.group, name)? {
        return Ok(Some(format!("There is already a group called “{name}”.")));
    }
    channels.retain(|id| !edit.remove.contains(id));
    channels.extend(edit.add);
    conn.execute(
        "INSERT OR REPLACE INTO channel_group (id, name, channels) VALUES (?1, ?2, ?3)",
        (edit.group, name, Json(channels)),
    )?;
    touch(conn, Entity::Group, edit.group)?;
    Ok(None)
}

fn is_taken(conn: &Connection, id: Id, name: &str) -> rusqlite::Result<bool> {
    let names = conn
        .prepare("SELECT name FROM channel_group WHERE id != ?1")?
        .query_map([id], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    Ok(names.iter().any(|other| is_same_name(other, name)))
}

pub fn delete(conn: &Connection, id: Id) -> rusqlite::Result<()> {
    if conn.execute("DELETE FROM channel_group WHERE id = ?1", [id])? > 0 {
        touch(conn, Entity::Group, id)?;
    }
    Ok(())
}
