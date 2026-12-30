//! Discord with two bots and a few channels, as its docs describe it: <https://docs.discord.com/developers/reference>. The
//! errors are from <https://docs.discord.com/developers/topics/opcodes-and-status-codes#json>.

use std::collections::HashMap;

use axum::{
    body::Body,
    http::{HeaderMap, Method, Response},
};
use serde_json::{Value, json};

use super::{fake::json_answer, telegram::read};
use crate::time::{to_iso, unix_now, unix_now_ms};

pub const TOKEN: &str = "OTAw.key-that-nobody-may-see";
/// Another token of the same bot.
pub const NEW_TOKEN: &str = "OTAw.new-key-that-nobody-may-see";
/// Another bot on the same server.
pub const OTHER_BOT: &str = "OTAx.key-that-nobody-may-see";

/// A server.
pub const ACME: &str = "100";
/// Its channels.
pub const NEWS: &str = "200";
pub const ANNOUNCEMENTS: &str = "201";
pub const FORUM: &str = "202";
/// The bots cannot see this one.
pub const SECRET: &str = "203";
/// Two categories.
pub const PUBLIC: &str = "210";
pub const TEAM: &str = "211";

pub const VIEW: u64 = 1 << 10;
pub const SEND: u64 = 1 << 11;
pub const ATTACH: u64 = 1 << 15;
pub const HISTORY: u64 = 1 << 16;
pub const ALL: u64 = VIEW | SEND | (1 << 14) | ATTACH | HISTORY;

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub id: String,
    /// 0 for a message, 19 for an answer to one, and 7 if Discord says that somebody joined.
    pub kind: u8,
    pub channel: String,
    /// The id of a user.
    pub author: String,
    pub text: String,
    /// The name, the type and the size of each file.
    pub files: Vec<(String, String, usize)>,
    pub reply_to: Option<String>,
}

pub struct Discord {
    /// The names of the two bots.
    pub names: [&'static str; 2],
    pub servers: Vec<Value>,
    pub channels: Vec<Value>,
    /// What the bots may do in each channel.
    pub rights: HashMap<&'static str, u64>,
    pub messages: Vec<Message>,
    /// The nonces of the last minutes with their authors and messages.
    pub nonces: Vec<(String, String, String)>,
}

impl Default for Discord {
    fn default() -> Self {
        let channel = |id, kind, name, position| {
            json!({
                "id": id, "type": kind, "guild_id": ACME, "name": name, "position": position,
                "parent_id": null, "permission_overwrites": [],
            })
        };
        Self {
            names: ["Piggy", "Otter"],
            servers: vec![json!({ "id": ACME, "name": "Acme" })],
            channels: vec![
                channel(ANNOUNCEMENTS, 5, "announcements", 2),
                channel(NEWS, 0, "news", 1),
                channel(FORUM, 15, "questions", 3),
                channel(SECRET, 0, "secret", 4),
                channel(TEAM, 4, "Team", 1),
                channel(PUBLIC, 4, "Public", 0),
                json!({ "id": "300", "type": 1, "recipients": [] }),
            ],
            rights: HashMap::from([
                (NEWS, ALL),
                (ANNOUNCEMENTS, ALL),
                (FORUM, ALL),
                (TEAM, ALL),
                (PUBLIC, ALL),
                ("300", ALL),
            ]),
            messages: Vec::new(),
            nonces: Vec::new(),
        }
    }
}

/// An id has the time in it: <https://docs.discord.com/developers/reference#snowflakes>. `index` tells those of the same
/// time apart.
pub fn id_at(seconds: i64, index: usize) -> String {
    let milliseconds = seconds as u64 * 1_000 - 1_420_070_400_000;
    ((milliseconds << 22) + index as u64).to_string()
}

fn refused(status: u16, code: u32, message: &str) -> Response<Body> {
    json_answer(status, &json!({ "message": message, "code": code }))
}

/// <https://docs.discord.com/developers/reference#error-messages>
fn invalid(field: &str, code: &str, reason: &str) -> Response<Body> {
    let errors = json!({ field: { "_errors": [{ "code": code, "message": reason }] } });
    let error = json!({ "message": "Invalid Form Body", "code": 50035, "errors": errors });
    json_answer(400, &error)
}

impl Discord {
    /// A message that somebody wrote some minutes from now.
    pub fn add(&mut self, author: &str, text: &str, minutes: i64) {
        self.messages.push(Message {
            id: id_at(unix_now() + minutes * 60, self.messages.len() + 1),
            kind: 0,
            channel: NEWS.into(),
            author: author.into(),
            text: text.into(),
            files: Vec::new(),
            reply_to: None,
        });
    }

    pub fn answer(
        &mut self,
        method: &Method,
        path: &str,
        query: &HashMap<String, String>,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Response<Body> {
        let header = |name| {
            headers
                .get(name)
                .map_or("", |value| value.to_str().unwrap())
        };
        // https://docs.discord.com/developers/reference#user-agent
        if !header("user-agent").starts_with("DiscordBot (https://") {
            return refused(403, 40333, "internal network error");
        }
        let bot = match header("authorization").strip_prefix("Bot ") {
            Some(TOKEN | NEW_TOKEN) => ("900", self.names[0]),
            Some(OTHER_BOT) => ("901", self.names[1]),
            _ => return refused(401, 0, "401: Unauthorized"),
        };
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        match (method.as_str(), &parts[..]) {
            ("GET", ["users", "@me"]) => {
                json_answer(200, &json!({ "id": bot.0, "username": bot.1, "bot": true }))
            }
            ("GET", ["applications", "@me"]) => {
                json_answer(200, &json!({ "id": format!("8{}", bot.0), "name": bot.1 }))
            }
            ("GET", ["users", "@me", "guilds"]) => json_answer(200, &json!(self.servers)),
            ("GET", ["guilds", id]) => match self.servers.iter().find(|one| one["id"] == *id) {
                Some(server) => json_answer(200, server),
                None => refused(404, 10004, "Unknown Guild"),
            },
            // https://docs.discord.com/developers/resources/guild#get-guild-channels
            ("GET", ["guilds", id, "channels"]) => {
                let channels = self.channels.iter().filter(|channel| {
                    let rights = self.rights.get(channel["id"].as_str().unwrap());
                    channel["guild_id"] == *id && rights.is_some_and(|rights| rights & VIEW != 0)
                });
                json_answer(200, &channels.cloned().collect())
            }
            (_, ["channels", id, rest @ ..]) => {
                let known = self.channels.iter().find(|channel| channel["id"] == *id);
                let Some(channel) = known.cloned() else {
                    return refused(404, 10003, "Unknown Channel");
                };
                let rights = self.rights.get(id).copied().unwrap_or_default();
                if rights & (VIEW | 1 << 3) == 0 {
                    return refused(403, 50001, "Missing Access");
                }
                match (method.as_str(), rest) {
                    ("GET", []) => json_answer(200, &channel),
                    // https://docs.discord.com/developers/resources/channel#get-channel-member-permissions
                    ("GET", ["permissions", "member", user]) => {
                        assert_eq!(*user, bot.0);
                        json_answer(200, &json!({ "permissions": rights.to_string() }))
                    }
                    ("GET", ["messages"]) => self.list(id, rights, query),
                    ("GET", ["messages", message]) => {
                        let mut messages = self.messages.iter();
                        match messages.find(|one| one.id == *message && one.channel == *id) {
                            Some(message) => json_answer(200, &message.to_json()),
                            None => refused(404, 10008, "Unknown Message"),
                        }
                    }
                    ("POST", ["messages"]) => self.create(id, rights, bot.0, headers, body),
                    _ => refused(404, 0, "404: Not Found"),
                }
            }
            _ => refused(404, 0, "404: Not Found"),
        }
    }

    /// <https://docs.discord.com/developers/resources/message#get-channel-messages>
    fn list(&self, channel: &str, rights: u64, query: &HashMap<String, String>) -> Response<Body> {
        let limit: usize = query
            .get("limit")
            .map_or(50, |limit| limit.parse().unwrap());
        assert!((1..=100).contains(&limit));
        let number = |id: &str| id.parse::<u64>().unwrap();
        let before = query.get("before").map_or(u64::MAX, |id| number(id));
        let mut messages: Vec<&Message> = self.messages.iter().collect();
        messages.retain(|one| one.channel == channel && number(&one.id) < before);
        messages.sort_by_key(|one| std::cmp::Reverse(number(&one.id)));
        // There is no error for that.
        if rights & (HISTORY | 1 << 3) == 0 {
            messages.clear();
        }
        let messages = messages.into_iter().take(limit).map(Message::to_json);
        json_answer(200, &messages.collect())
    }

    /// <https://docs.discord.com/developers/resources/message#create-message>
    fn create(
        &mut self,
        channel: &str,
        rights: u64,
        author: &str,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Response<Body> {
        let (fields, files) = read(headers, body);
        let fields = match fields.get("payload_json") {
            Some(payload) => payload.clone(),
            None => Value::Object(fields),
        };
        let may = |right| rights & (right | 1 << 3) != 0;
        if !may(SEND) || (!files.is_empty() && !may(ATTACH)) {
            return refused(403, 50013, "Missing Permissions");
        }
        let text = fields["content"].as_str().unwrap().trim();
        if text.chars().count() > 2_000 {
            let reason = "Must be 2000 or fewer in length.";
            return invalid("content", "BASE_TYPE_MAX_LENGTH", reason);
        }
        if text.is_empty() && files.is_empty() {
            return refused(400, 50006, "Cannot send an empty message");
        }
        if files.len() > 10 {
            let reason = "Maximum number of attachments in a message reached (10)";
            return refused(400, 30015, reason);
        }
        let described = fields["attachments"].as_array().map_or(&[][..], |all| all);
        assert_eq!(described.len(), files.len());
        let files = described.iter().enumerate().map(|(index, file)| {
            let (mime, size) = files[&format!("files[{index}]")].clone();
            (file["filename"].as_str().unwrap().to_owned(), mime, size)
        });
        let files = files.collect();
        let reply_to = fields["message_reference"]["message_id"].as_str();
        if let Some(before) = reply_to {
            if !may(HISTORY) {
                let reason = "Cannot reply without permission to read message history";
                return refused(400, 160002, reason);
            }
            if !self.messages.iter().any(|one| one.id == before) {
                let code = "MESSAGE_REFERENCE_UNKNOWN_MESSAGE";
                return invalid("message_reference", code, "Unknown message");
            }
        }
        let nonce = fields["nonce"].as_str().unwrap();
        assert!(nonce.len() <= 25 && fields["enforce_nonce"] == true);
        let key = |one: &&(String, String, String)| one.0 == author && one.1 == nonce;
        if let Some((_, _, message)) = self.nonces.iter().find(key) {
            // Also if somebody deleted it: https://github.com/discord/discord-api-docs/pull/6647
            let known = self.messages.iter().find(|one| one.id == *message);
            let deleted = Message {
                id: message.clone(),
                kind: 0,
                channel: channel.into(),
                author: author.into(),
                text: text.into(),
                files,
                reply_to: None,
            };
            return json_answer(200, &known.unwrap_or(&deleted).to_json());
        }
        let message = Message {
            id: id_at(
                unix_now_ms() / 1_000,
                self.nonces.len() + self.messages.len(),
            ),
            kind: if reply_to.is_some() { 19 } else { 0 },
            channel: channel.into(),
            author: author.into(),
            text: text.into(),
            files,
            reply_to: reply_to.map(Into::into),
        };
        let nonce = (author.to_owned(), nonce.to_owned(), message.id.clone());
        self.nonces.push(nonce);
        let answer = message.to_json();
        self.messages.push(message);
        json_answer(200, &answer)
    }
}

impl Message {
    /// <https://docs.discord.com/developers/resources/message#message-object>. The docs do not say whether a list has the
    /// nonces, so this one has none.
    fn to_json(&self) -> Value {
        let files = self.files.iter().enumerate();
        let files = files.map(|(index, (name, mime, size))| {
            json!({ "id": index.to_string(), "filename": name, "content_type": mime, "size": size })
        });
        let mut message = json!({
            "id": self.id, "channel_id": self.channel, "content": self.text, "timestamp": to_iso(unix_now()),
            "author": { "id": self.author }, "attachments": files.collect::<Vec<_>>(), "type": self.kind,
        });
        if let Some(before) = &self.reply_to {
            message["message_reference"] = json!({
                "type": 0, "message_id": before, "channel_id": self.channel, "guild_id": ACME,
            });
        }
        message
    }
}
