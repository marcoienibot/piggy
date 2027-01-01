//! The channels that the services and Piggy itself publish to. Browsers only read them.

use piggy_rules::{Account, Rules, Service};
use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::{
    db::{Json, Name},
    delivery,
    id::Id,
    services::Outlet,
    sync::{Entity, touch},
    time::unix_now,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    pub service: Service,
    /// What the service calls the platform. `piggy_rules::find` knows it.
    pub platform: String,
    pub name: String,
    /// Without "@".
    pub handle: Option<String>,
    /// What Buffer calls the type of the channel, such as `page`.
    pub kind: Option<String>,
    pub state: State,
    /// What the user should know about the channel.
    pub note: Option<String>,
    /// The limit that the service reports, if it does.
    pub text_limit: Option<u32>,
    pub reminders: Reminders,
    pub default_reminder: bool,
    pub slots: Option<Slots>,
    /// The boards of Pinterest, from Buffer.
    pub boards: Option<Vec<Board>>,
    /// The JSON schema of the settings, from Postiz.
    pub schema: Option<Value>,
    pub tools: Vec<Tool>,
    /// The settings of the last post that was handed over.
    pub defaults: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Ready,
    /// The user has to do something at the service first.
    Reconnect,
    /// The service does not have it any more, or is not connected.
    Gone,
}

/// Whether the service reminds a person to publish, instead of publishing by itself.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reminders {
    Never,
    Choice,
    Always,
}

/// How many posts the plan lets the user schedule.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slots {
    pub limit: u32,
    pub used: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Board {
    pub id: String,
    pub name: String,
}

/// Something that Postiz or the network can look up for the settings, such as the flairs of a subreddit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub params: Vec<Param>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub key: String,
    pub description: String,
}

/// A channel, and how to find it at the service.
#[derive(Clone, Debug)]
pub struct Stored {
    pub remote_id: String,
    /// What else it takes to find it: its organization at Buffer, or the id that a group on Telegram has now, if it has
    /// got another one since.
    pub organization: Option<String>,
    pub channel: Channel,
}

impl Channel {
    /// The platform, for the user.
    pub fn platform_name(&self) -> &str {
        piggy_rules::find(self.service, &self.platform)
            .map_or(&self.platform, |rules| rules.platform.name)
    }

    /// The user publishes there by hand. See [`Outlet::is_manual`].
    pub fn is_manual(&self) -> bool {
        piggy_rules::find(self.service, &self.platform).is_some_and(Rules::is_manual)
    }

    /// Why nothing can be published to it, if that is so.
    pub fn not_ready(&self) -> Option<String> {
        match self.state {
            State::Ready => None,
            State::Reconnect => Some(self.note.clone().unwrap_or_else(|| {
                format!(
                    "{} has lost access to this channel. Connect it again there.",
                    self.service
                )
            })),
            State::Gone => Some("This channel is not connected any more.".into()),
        }
    }

    /// What applies if the user chose `reminder`, or nothing.
    pub fn reminder(&self, choice: Option<bool>) -> bool {
        match self.reminders {
            Reminders::Never => false,
            Reminders::Choice => choice.unwrap_or(self.default_reminder),
            Reminders::Always => true,
        }
    }
}

impl Stored {
    pub fn outlet(&self) -> Outlet {
        Outlet::new(self.channel.service, self.id(), &self.channel.platform)
    }

    /// Always the same for the same channel. So nothing is published twice after the service was
    /// connected again, not even with a backup from before it was connected.
    pub fn id(&self) -> Id {
        id(self.channel.service, &self.remote_id)
    }
}

pub fn id(service: Service, remote_id: &str) -> Id {
    let hash = Sha256::digest(format!("{service:?} {remote_id}"));
    Id::from_hash(&hash.into())
}

fn from_row(row: &Row) -> rusqlite::Result<Stored> {
    Ok(Stored {
        remote_id: row.get(0)?,
        organization: row.get(1)?,
        channel: row.get::<_, Json<_>>(2)?.0,
    })
}

pub fn read(conn: &Connection, id: Id) -> rusqlite::Result<Option<Stored>> {
    let sql = "SELECT remote_id, organization, data FROM channel WHERE id = ?1";
    conn.query_row(sql, [id], from_row).optional()
}

/// The channels that posts can be for.
pub fn connected(conn: &Connection) -> rusqlite::Result<Vec<Stored>> {
    let channels: Vec<Stored> = conn
        .prepare("SELECT remote_id, organization, data FROM channel ORDER BY service, rowid")?
        .query_map((), from_row)?
        .collect::<Result<_, _>>()?;
    let is_connected = |stored: &Stored| stored.channel.state != State::Gone;
    Ok(channels.into_iter().filter(is_connected).collect())
}

/// The groups of channels that seem to publish to the same account in different ways.
pub fn same_accounts(channels: &[Stored]) -> Vec<Vec<Id>> {
    let account = |Stored { channel, .. }: &Stored| Account {
        service: channel.service,
        platform: channel.platform.clone(),
        name: channel.name.clone(),
        handle: channel.handle.clone(),
    };
    let accounts: Vec<Account> = channels.iter().map(account).collect();
    let groups = piggy_rules::same_accounts(&accounts).into_iter();
    groups
        .map(|group| {
            group
                .into_iter()
                .map(|index| channels[index].id())
                .collect()
        })
        .collect()
}

/// All channels of a service, also the ones that are gone.
pub fn of_service(conn: &Connection, service: Service) -> rusqlite::Result<Vec<Stored>> {
    conn.prepare("SELECT remote_id, organization, data FROM channel WHERE service = ?1")?
        .query_map([Name(service)], from_row)?
        .collect()
}

/// Does nothing if it is the same as before, so that browsers have nothing to fetch.
fn write(conn: &Connection, stored: &Stored) -> rusqlite::Result<()> {
    let id = stored.id();
    let before = read(conn, id)?;
    if before.is_some_and(|before| {
        before.channel == stored.channel && before.organization == stored.organization
    }) {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO channel (id, service, remote_id, organization, data) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (id) DO UPDATE SET organization = ?4, data = ?5",
        (
            id,
            Name(stored.channel.service),
            &stored.remote_id,
            &stored.organization,
            Json(&stored.channel),
        ),
    )?;
    touch(conn, Entity::Channel, id)
}

/// Stores the channels that a service has now. The others are gone.
pub fn replace(conn: &Connection, service: Service, now: Vec<Stored>) -> rusqlite::Result<()> {
    for mut old in of_service(conn, service)? {
        if !now.iter().any(|stored| stored.remote_id == old.remote_id) {
            old.channel.state = State::Gone;
            old.channel.note = None;
            write(conn, &old)?;
        }
    }
    now.into_iter().try_for_each(|stored| store(conn, stored))
}

/// Stores a channel that was loaded just now.
pub fn store(conn: &Connection, mut stored: Stored) -> rusqlite::Result<()> {
    if let Some(before) = read(conn, stored.id())? {
        stored.channel.defaults = before.channel.defaults;
        if before.channel.state == State::Gone {
            // Nobody could ask about its posts in the meantime, or take one back.
            delivery::ask_about_scheduled(conn, unix_now(), Some(stored.id()))?;
        }
    }
    write(conn, &stored)
}

/// Notes the id that the network knows a channel by from now on. For Piggy, it stays the same channel.
pub fn has_moved(conn: &Connection, id: Id, to: &str) -> rusqlite::Result<()> {
    if let Some(mut stored) = read(conn, id)? {
        stored.organization = Some(to.to_owned());
        write(conn, &stored)?;
    }
    Ok(())
}

/// Changes what Piggy itself knows about a channel.
pub fn update(
    conn: &Connection,
    id: Id,
    change: impl FnOnce(&mut Channel),
) -> rusqlite::Result<()> {
    if let Some(mut stored) = read(conn, id)? {
        change(&mut stored.channel);
        write(conn, &stored)?;
    }
    Ok(())
}
