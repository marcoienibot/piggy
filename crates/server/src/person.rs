//! The address book of the user. `piggy_rules::write_out` puts it into the texts.

use std::collections::BTreeMap;

use piggy_rules::{Person, is_name, is_same_name};
use rusqlite::{Connection, OptionalExtension};
use serde::Deserialize;

use crate::{
    db::Json,
    id::Id,
    sync::{Entity, touch},
};

// In characters.
const MAX_TEXT: usize = 200;
const MAX_NETWORK: usize = 100;

/// Adds somebody, or changes the fields that are set.
#[derive(Deserialize)]
pub struct SavePerson {
    pub person: Id,
    /// Otherwise, a change of somebody who was removed in the meantime would bring back only a part of them.
    #[serde(default)]
    is_new: bool,
    #[serde(default)]
    name: Option<String>,
    /// Only what changed. Without a text, the network gets the name.
    #[serde(default)]
    texts: BTreeMap<String, Option<String>>,
}

pub fn read(conn: &Connection, id: Id) -> rusqlite::Result<Option<Person>> {
    let sql = "SELECT name, texts FROM person WHERE id = ?1";
    conn.query_row(sql, [id], from_row).optional()
}

pub fn all(conn: &Connection) -> rusqlite::Result<Vec<Person>> {
    conn.prepare("SELECT name, texts FROM person")?
        .query_map((), from_row)?
        .collect()
}

fn from_row(row: &rusqlite::Row) -> rusqlite::Result<Person> {
    Ok(Person {
        name: row.get(0)?,
        texts: row.get::<_, Json<_>>(1)?.0,
    })
}

/// Returns what to tell the user, if it was refused.
pub fn save(conn: &Connection, edit: SavePerson) -> rusqlite::Result<Option<String>> {
    let old = read(conn, edit.person)?;
    if old.is_none() && !edit.is_new {
        return Ok(Some(
            "This person was removed from the address book on another device.".into(),
        ));
    }
    let Person { name, mut texts } = old.unwrap_or_default();
    let name = edit.name.unwrap_or(name);
    if !is_name(&name) {
        return Ok(Some(
            "A name starts with a letter or a digit, has at most 100 characters, and none of them is {, } or =."
                .into(),
        ));
    }
    if is_taken(conn, edit.person, &name)? {
        return Ok(Some(format!(
            "There is already somebody called “{name}” in your address book."
        )));
    }
    for (network, text) in edit.texts {
        let text = text.unwrap_or_default();
        let text = text.trim();
        if text.is_empty() {
            texts.remove(&network);
            continue;
        }
        let is_too_long = text.chars().count() > MAX_TEXT || network.chars().count() > MAX_NETWORK;
        if is_too_long || text.contains(char::is_control) {
            return Ok(Some(format!(
                "What Piggy writes for “{name}” can have at most {MAX_TEXT} characters, in one line."
            )));
        }
        texts.insert(network, text.to_owned());
    }
    conn.execute(
        "INSERT OR REPLACE INTO person (id, name, texts) VALUES (?1, ?2, ?3)",
        (edit.person, name, Json(texts)),
    )?;
    touch(conn, Entity::Person, edit.person)?;
    Ok(None)
}

/// Otherwise nobody could tell whom a text means.
fn is_taken(conn: &Connection, id: Id, name: &str) -> rusqlite::Result<bool> {
    let names = conn
        .prepare("SELECT name FROM person WHERE id != ?1")?
        .query_map([id], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    Ok(names.iter().any(|other| is_same_name(other, name)))
}

pub fn delete(conn: &Connection, id: Id) -> rusqlite::Result<()> {
    if conn.execute("DELETE FROM person WHERE id = ?1", [id])? > 0 {
        touch(conn, Entity::Person, id)?;
    }
    Ok(())
}
