//! Telegram with a bot and a few chats, as the docs and the source of its API describe it. The names of functions are from
//! <https://github.com/tdlib/telegram-bot-api/blob/master/telegram-bot-api/Client.cpp>.

use std::collections::HashMap;

use axum::{
    body::Body,
    http::{HeaderMap, Response, header},
};
use serde_json::{Map, Value, json};

use super::fake::json_answer;
use crate::time::unix_now;

pub const TOKEN: &str = "123456:key-that-nobody-may-see";
/// Another token of the same bot.
pub const NEW_TOKEN: &str = "123456:new-key-that-nobody-may-see";
/// Another bot in the same chats. It came there after groups had moved, so it does not know their old ids.
pub const OTHER_BOT: &str = "654321:key-that-nobody-may-see";
/// The bot is an administrator of this public channel.
pub const NEWS: i64 = -1_001_234_567_890;
/// The bot is a member of this private group.
pub const BAKERS: i64 = -1_009_876_543_210;
/// A small group, which has no links.
pub const TEAM: i64 = -4_567;
/// The bot is not in this channel.
pub const OTHER: i64 = -1_005_555_555_555;

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub id: i64,
    pub chat: i64,
    pub text: String,
    /// The type and the size of each file.
    pub files: Vec<(String, usize)>,
    pub reply_to: Option<i64>,
}

pub struct Telegram {
    /// As `getChat` shows them.
    pub chats: Vec<Value>,
    /// The bot in each chat, as `getChatMember` shows it.
    pub members: HashMap<i64, Value>,
    pub updates: Vec<Value>,
    pub messages: Vec<Message>,
    /// The new ids of groups.
    pub moved: HashMap<i64, i64>,
    /// The first parts of an album get out, and the others do not.
    pub breaks_albums: bool,
    /// Large chats get a video only later, and until then it has no id.
    pub is_slow: bool,
}

pub fn administrator() -> Value {
    json!({ "status": "administrator", "can_post_messages": true, "user": { "id": 123456 } })
}

pub fn member(status: &str) -> Value {
    json!({ "status": status, "user": { "id": 123456 } })
}

impl Default for Telegram {
    fn default() -> Self {
        let everything = json!({
            "can_send_messages": true, "can_send_photos": true, "can_send_videos": true,
        });
        Self {
            chats: vec![
                json!({ "id": NEWS, "type": "channel", "title": "Acme News", "username": "acmenews" }),
                json!({
                    "id": BAKERS, "type": "supergroup", "title": "The Bakers",
                    "permissions": everything,
                }),
                json!({ "id": TEAM, "type": "group", "title": "The Team", "permissions": everything }),
                json!({ "id": OTHER, "type": "channel", "title": "Other News", "username": "other" }),
                json!({ "id": 77, "type": "private", "first_name": "Ada", "username": "ada_l" }),
            ],
            members: HashMap::from([
                (NEWS, administrator()),
                (BAKERS, member("member")),
                (TEAM, member("member")),
            ]),
            updates: Vec::new(),
            messages: Vec::new(),
            moved: HashMap::new(),
            breaks_albums: false,
            is_slow: false,
        }
    }
}

/// An answer about something that Telegram did not do.
fn refused(code: u16, reason: &str) -> Response<Body> {
    let error = json!({ "ok": false, "error_code": code, "description": reason });
    json_answer(code, &error)
}

fn done(result: &Value) -> Response<Body> {
    json_answer(200, &json!({ "ok": true, "result": result }))
}

/// What a request needs, as in `AccessRights`.
#[derive(Clone, Copy, PartialEq)]
enum Access {
    Read,
    ReadMembers,
    Write,
}

/// What a request asks for, and its files by name.
pub type Request = (Map<String, Value>, HashMap<String, (String, usize)>);

pub fn read(headers: &HeaderMap, body: &[u8]) -> Request {
    let kind = headers[header::CONTENT_TYPE].to_str().unwrap();
    let Some((_, boundary)) = kind.split_once("boundary=") else {
        let fields: Value = serde_json::from_slice(body).unwrap();
        return (fields.as_object().unwrap().clone(), HashMap::new());
    };
    // One character for each byte, because the files are no text.
    let body: String = body.iter().map(|byte| char::from(*byte)).collect();
    let (mut fields, mut files) = (Map::new(), HashMap::new());
    for part in body.split(&format!("--{boundary}")) {
        let Some((head, content)) = part.split_once("\r\n\r\n") else {
            continue;
        };
        let content = content.strip_suffix("\r\n").unwrap();
        let after = |name: &str| {
            let (_, rest) = head.split_once(name)?;
            rest.split(['"', '\r']).next().map(str::to_owned)
        };
        let name = after(" name=\"").unwrap();
        if head.contains("filename=") {
            let mime = head.lines().find_map(|line| {
                let (name, mime) = line.split_once(": ")?;
                name.eq_ignore_ascii_case("content-type").then_some(mime)
            });
            files.insert(name, (mime.unwrap().to_owned(), content.chars().count()));
            continue;
        }
        let bytes: Vec<u8> = content.chars().map(|byte| byte as u8).collect();
        let text = String::from_utf8(bytes).unwrap();
        let value = match &*name {
            "caption" | "chat_id" => Value::String(text),
            _ => serde_json::from_str(&text).unwrap(),
        };
        fields.insert(name, value);
    }
    (fields, files)
}

impl Telegram {
    fn find(&self, chat: &Value) -> Option<Value> {
        let name = chat
            .as_str()
            .map_or_else(|| chat.to_string(), str::to_owned);
        let mut chats = self.chats.iter();
        let is_it = |chat: &&Value| match name.strip_prefix('@') {
            Some(handle) => chat["username"] == handle,
            None => chat["id"].as_i64() == name.parse().ok(),
        };
        chats.find(is_it).cloned()
    }

    pub fn answer(
        &mut self,
        token: &str,
        method: &str,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Response<Body> {
        if ![TOKEN, NEW_TOKEN, OTHER_BOT].contains(&token) {
            return refused(401, "Unauthorized");
        }
        let (fields, files) = read(headers, body);
        match method {
            "getMe" => {
                return done(
                    &json!({ "id": 123456, "first_name": "Piggy", "username": "acme_bot" }),
                );
            }
            "getUpdates" => return done(&json!(self.updates)),
            _ => {}
        }
        let is_known = |chat: &Value| {
            let id = chat["id"].as_i64().unwrap();
            token != OTHER_BOT || !self.moved.contains_key(&id)
        };
        let Some(chat) = self.find(&fields["chat_id"]).filter(is_known) else {
            return refused(400, "Bad Request: chat not found");
        };
        let access = match method {
            // The bot only asks about itself.
            "getChat" | "getChatMember" => Access::Read,
            "getChatMemberCount" => Access::ReadMembers,
            _ => Access::Write,
        };
        if let Some(problem) = self.problem(&chat, access) {
            return problem;
        }
        match method {
            "getChat" => done(&chat),
            "getChatMember" => done(&self.me(&chat)),
            "getChatMemberCount" => done(&json!(12)),
            _ => self.write(method, &chat, &fields, &files),
        }
    }

    /// The bot in a chat. A group that became a supergroup has no members any more.
    fn me(&self, chat: &Value) -> Value {
        let id = chat["id"].as_i64().unwrap();
        let me = self.members.get(&id);
        let me = me.filter(|_| !self.moved.contains_key(&id));
        me.cloned().unwrap_or_else(|| member("left"))
    }

    /// `check_chat_access`: why the bot cannot do something in a chat.
    fn problem(&self, chat: &Value, access: Access) -> Option<Response<Body>> {
        let id = chat["id"].as_i64().unwrap();
        let kind = chat["type"].as_str().unwrap();
        let me = self.me(chat);
        let is_kicked = me["status"] == "kicked";
        let has_left = me["status"] == "left" || me["is_member"] == false;
        let matters = if kind == "group" {
            access != Access::Read
        } else {
            is_kicked || chat["username"].is_null() || access == Access::Write
        };
        if kind == "private" || !matters {
            return None;
        }
        if let Some(moved) = self.moved.get(&id) {
            let reason = "Bad Request: group chat was upgraded to a supergroup chat";
            let error = json!({
                "ok": false, "error_code": 400, "description": reason,
                "parameters": { "migrate_to_chat_id": moved },
            });
            return Some(json_answer(400, &error));
        }
        let reason = match (is_kicked, has_left) {
            (true, _) => "was kicked from",
            (_, true) => "is not a member of",
            _ => return None,
        };
        let reason = format!("Forbidden: bot {reason} the {kind} chat");
        Some(refused(403, &reason))
    }

    fn write(
        &mut self,
        method: &str,
        chat: &Value,
        fields: &Map<String, Value>,
        files: &HashMap<String, (String, usize)>,
    ) -> Response<Body> {
        let reply_to = fields.get("reply_parameters");
        let reply_to = reply_to.map(|reply| reply["message_id"].as_i64().unwrap());
        if reply_to.is_some_and(|id| !self.messages.iter().any(|one| one.id == id)) {
            return refused(400, "Bad Request: message to be replied not found");
        }
        let text = |field: Option<&Value>| {
            let text = field.and_then(Value::as_str).unwrap_or_default();
            text.trim().to_owned()
        };
        let messages = match method {
            "sendMessage" => vec![(text(fields.get("text")), vec![])],
            "sendPhoto" => vec![(text(fields.get("caption")), vec![files["photo"].clone()])],
            "sendVideo" => vec![(text(fields.get("caption")), vec![files["video"].clone()])],
            "sendMediaGroup" => {
                let items = fields["media"].as_array().unwrap();
                assert!((2..=10).contains(&items.len()));
                let items = items.iter().map(|item| {
                    let file = item["media"].as_str().unwrap();
                    let file = files[file.strip_prefix("attach://").unwrap()].clone();
                    assert!(file.0.starts_with("video") == (item["type"] == "video"));
                    (text(item.get("caption")), vec![file])
                });
                items.collect()
            }
            other => panic!("{other}"),
        };
        let limit = if files.is_empty() { 4_096 } else { 1_024 };
        let first = &messages[0].0;
        if first.encode_utf16().count() > limit {
            return refused(400, "Bad Request: message is too long");
        }
        if first.is_empty() && files.is_empty() {
            return refused(400, "Bad Request: message text is empty");
        }
        let amount = if self.breaks_albums {
            1
        } else {
            messages.len()
        };
        let mut sent = Vec::new();
        for (text, files) in messages.into_iter().take(amount) {
            let message = Message {
                id: match self.is_slow {
                    true => 0,
                    false => self.messages.len() as i64 + 1,
                },
                chat: chat["id"].as_i64().unwrap(),
                text,
                files,
                reply_to,
            };
            sent.push(json!({ "message_id": message.id, "date": unix_now(), "chat": chat }));
            self.messages.push(message);
        }
        if self.breaks_albums {
            let reason = "Bad Request: Failed to send message #2 with the error message \"No\"";
            return refused(400, reason);
        }
        match method {
            "sendMediaGroup" => done(&json!(sent)),
            _ => done(&sent[0]),
        }
    }
}
