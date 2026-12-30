//! Telegram: <https://core.telegram.org/bots/api>. A bot of the user writes into a channel or a group.
//!
//! Telegram has no key that keeps it from taking a message twice, and a bot cannot see what it has sent. So nothing is
//! sent again unless Telegram certainly did not take it. Without a clear answer, the user has to look.
//!
//! The docs do not say when it is certain, but the source does: <https://github.com/tdlib/telegram-bot-api>. The server
//! explains every error (`JsonQueryError`).
//!
//! The token is a part of every address. So no address may get into an error or a log.

use std::time::{Duration, Instant};

use piggy_rules::Service;
use reqwest::{
    Method, RequestBuilder, StatusCode,
    header::CONTENT_TYPE,
    multipart::{self, Part as FormPart},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use super::Part;
use crate::{
    channel::{Channel, Reminders, State, Stored},
    services::{ApiKey, Cause, Failure, Media, Segment, Services, Submission, http},
    time::unix_now,
};

/// In the catalog.
pub const PLATFORM: &str = "telegram";
const NAME: &str = "Telegram";
const SECRET: &str = "bot token";
/// A thread does not wait longer than this until Telegram takes its next post.
const PATIENCE: Duration = Duration::from_secs(60);
/// The ids of channels and large groups start here, and go down. Links have them without this.
/// <https://core.telegram.org/api/bots/ids>
const FIRST_CHANNEL: i64 = -1_000_000_000_000;

const NO_CHAT: &str = "Enter the name of the channel or group, such as @acmenews, or the link to one of its posts. If it is private and has no posts yet, let Piggy find it.";
const NO_ID_YET: &str =
    "Telegram still works on the video of the post before, so nothing can answer that one yet.";
const INVITATION: &str = "A link with an invitation does not say which chat it is for. Let Piggy find the chat, or enter the link to one of its posts.";

#[derive(Deserialize)]
pub struct Form {
    token: ApiKey,
    /// A name, a link, or an id.
    chat: String,
}

/// To find the chats of a bot.
#[derive(Deserialize)]
pub struct Search {
    token: ApiKey,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Login {
    #[serde(serialize_with = "ApiKey::store")]
    token: ApiKey,
    /// Its name, without "@".
    pub bot: String,
    /// The id when it was connected. A group gets another one when it becomes a supergroup, and then Telegram says so.
    pub chat: i64,
}

pub struct Telegram<'a> {
    pub services: &'a Services,
    pub login: Login,
}

/// A chat that the user can choose.
#[derive(Debug, PartialEq, Serialize)]
pub struct Found {
    /// What the form takes.
    chat: String,
    name: String,
    handle: Option<String>,
    is_channel: bool,
}

#[derive(Deserialize)]
struct Me {
    id: i64,
    username: String,
}

#[derive(Clone, Deserialize)]
struct Chat {
    id: i64,
    #[serde(rename = "type")]
    kind: String,
    title: Option<String>,
    /// Only public ones have one.
    username: Option<String>,
    /// What the members of a group can do.
    #[serde(default)]
    permissions: Rights,
}

/// The bot in a chat.
#[derive(Deserialize)]
struct Member {
    status: String,
    can_post_messages: Option<bool>,
    /// Somebody who is restricted can have left.
    is_member: Option<bool>,
    #[serde(flatten)]
    rights: Rights,
}

#[derive(Clone, Default, Deserialize)]
struct Rights {
    can_send_messages: Option<bool>,
    can_send_photos: Option<bool>,
    can_send_videos: Option<bool>,
}

#[derive(Deserialize)]
struct Message {
    /// 0 for a video that a large chat gets only later.
    message_id: i64,
    date: i64,
    chat: Chat,
}

/// What Telegram says if it did not do something. <https://core.telegram.org/bots/api#making-requests>
#[derive(Deserialize)]
struct Refusal {
    ok: bool,
    error_code: u16,
    description: String,
    #[serde(default)]
    parameters: Parameters,
}

#[derive(Default, Deserialize)]
struct Parameters {
    migrate_to_chat_id: Option<i64>,
    /// In seconds.
    retry_after: Option<i64>,
}

/// What Telegram answers to a request that is about a chat.
enum Reply {
    Result(Value),
    /// The group has another id by now, and nothing was done.
    Moved(i64),
}

/// The login that the user entered, if it works, and the channel for the chat.
pub async fn connect(services: &Services, form: Form) -> Result<(Login, Stored), Failure> {
    let token = token(&form.token)?;
    let chat = chat_of(&form.chat).map_err(Failure::refused)?;
    let login = Login {
        token,
        bot: String::new(),
        chat: 0,
    };
    let mut telegram = Telegram { services, login };
    let (login, stored) = telegram.load(&chat).await.map_err(new_login)?;
    telegram.login = login;
    Ok((telegram.login, stored))
}

/// The channels and groups in which something happened that the bot got to know during the last 24 hours, such as that
/// somebody added it. The newest one comes first.
pub async fn find_chats(services: &Services, search: &Search) -> Result<Vec<Found>, Failure> {
    let login = Login {
        token: token(&search.token)?,
        bot: String::new(),
        chat: 0,
    };
    let telegram = Telegram { services, login };
    // Without an offset, Telegram still has all of this for another program that asks. A list of the kinds of updates
    // would stay in use after this request.
    let request = telegram.request("getUpdates", Map::new(), &[]).await?;
    let answer = telegram.send(request).await?;
    if answer.status == StatusCode::CONFLICT {
        return Err(Failure::refused(
            "Another program gets the messages of this bot, so Piggy cannot look for its chats. Enter the name of the chat or the link to one of its posts, or make a bot that only Piggy uses.",
        ));
    }
    let Reply::Result(updates) = check(&answer, false).map_err(new_login)? else {
        return Err(nonsense());
    };
    let updates: Vec<Map<String, Value>> = read(updates)?;
    let mut chats: Vec<Chat> = Vec::new();
    for (kind, content) in updates.into_iter().flatten() {
        let Ok(chat) = serde_json::from_value::<Chat>(content["chat"].clone()) else {
            continue;
        };
        chats.retain(|known| known.id != chat.id);
        let status = content.pointer("/new_chat_member/status");
        let is_gone = kind == "my_chat_member"
            && matches!(status.and_then(Value::as_str), Some("left" | "kicked"));
        // The group goes on with another id.
        let has_moved = content.get("migrate_to_chat_id").is_some();
        if chat.can_be_used() && !is_gone && !has_moved {
            chats.push(chat);
        }
    }
    let found = chats.into_iter().rev().map(|chat| Found {
        chat: chat.id.to_string(),
        name: chat.name(),
        is_channel: chat.is_channel(),
        handle: chat.username,
    });
    Ok(found.collect())
}

/// The token, if it looks like one. Anything else would end up in the address of a request.
fn token(key: &ApiKey) -> Result<ApiKey, Failure> {
    let is_token = |key: &ApiKey| {
        let mut parts = key.0.splitn(2, ':');
        let (id, secret) = (
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
        );
        let is_secret = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
        !id.is_empty()
            && id.bytes().all(|byte| byte.is_ascii_digit())
            && !secret.is_empty()
            && secret.bytes().all(is_secret)
    };
    key.trimmed().filter(is_token).ok_or_else(|| {
        Failure::refused("Enter the token that BotFather gave you. It looks like 123456:ABC-DEF.")
    })
}

/// What the API takes for a chat that a person entered: `@name` or an id.
fn chat_of(text: &str) -> Result<String, &'static str> {
    let text = text.trim();
    let plain = text.split_once("://").map_or(text, |(_, rest)| rest);
    let sites = ["t.me/", "telegram.me/", "www.t.me/"];
    let path = sites.iter().find_map(|site| plain.strip_prefix(site));
    let path = path.map(|path| path.split(['?', '#']).next().unwrap_or_default());
    let parts: Vec<&str> = path.map_or_else(Vec::new, |path| path.split('/').collect());
    let name = match parts[..] {
        ["joinchat", ..] => return Err(INVITATION),
        [invitation, ..] if invitation.starts_with('+') => return Err(INVITATION),
        // The link to a post of a private chat.
        ["c", id, ..] => {
            let id: i64 = id.parse().map_err(|_| NO_CHAT)?;
            return Ok(FIRST_CHANNEL.checked_sub(id).ok_or(NO_CHAT)?.to_string());
        }
        // What the website shows of a channel.
        ["s", name, ..] | [name, ..] => name,
        [] => text.strip_prefix('@').unwrap_or(text),
    };
    if path.is_none() && name.parse::<i64>().is_ok_and(|id| id < 0) {
        return Ok(name.to_owned());
    }
    let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let is_name = name.starts_with(|first: char| first.is_ascii_alphabetic());
    if is_name && name.bytes().all(is_fine) {
        Ok(format!("@{name}"))
    } else {
        Err(NO_CHAT)
    }
}

/// What to say if the login did not work the first time.
fn new_login(failure: Failure) -> Failure {
    match failure.cause {
        Cause::Unauthorized if failure == Failure::unauthorized(NAME, SECRET) => Failure::new(
            failure.cause,
            "Telegram does not accept this bot token. Copy it again from BotFather.",
        ),
        _ => failure,
    }
}

impl Telegram<'_> {
    pub async fn channel(&self) -> Result<Stored, Failure> {
        let loaded = self.load(&self.login.chat.to_string()).await;
        loaded.map(|(_, stored)| stored)
    }

    /// The login for a chat, and its channel. Fails if the bot may not write there.
    async fn load(&self, chat: &str) -> Result<(Login, Stored), Failure> {
        let me: Me = self.get("getMe", Map::new()).await?;
        let (first, now, note) = self.look_at(chat, &me).await?;
        let login = Login {
            bot: me.username,
            chat: first,
            ..self.login.clone()
        };
        let stored = Stored {
            remote_id: format!("{PLATFORM} {first}"),
            organization: None,
            channel: Channel {
                service: Service::Direct,
                platform: PLATFORM.into(),
                name: now.name(),
                handle: now.username,
                kind: None,
                state: State::Ready,
                note,
                text_limit: None,
                reminders: Reminders::Never,
                default_reminder: false,
                slots: None,
                boards: None,
                schema: None,
                tools: Vec::new(),
                defaults: Map::new(),
            },
        };
        Ok((login, stored))
    }

    /// The id that a chat had at first, what it is now, and what the user should know about it. Fails if the bot may not
    /// write there.
    async fn look_at(&self, chat: &str, me: &Me) -> Result<(i64, Chat, Option<String>), Failure> {
        let mut chat = self.chat(chat).await?;
        let first = chat.id;
        let mut member = self.member(&chat, me).await?;
        if let Reply::Moved(id) = member {
            chat = self.chat(&id.to_string()).await?;
            member = self.member(&chat, me).await?;
        }
        let Reply::Result(member) = member else {
            return Err(nonsense());
        };
        let note = read::<Member>(member)?.check(&chat, me)?;
        Ok((first, chat, note))
    }

    async fn chat(&self, id: &str) -> Result<Chat, Failure> {
        let chat = self.get("getChat", fields(json!({ "chat_id": id }))).await;
        let chat: Chat = chat.map_err(|failure| match failure.cause {
            Cause::Refused => Failure::refused(format!(
                "Telegram does not show this chat to the bot. Check the name, and add the bot to the chat first. {}",
                failure.message
            )),
            _ => failure,
        })?;
        if !chat.can_be_used() {
            return Err(Failure::refused(
                "This is the chat with a person. Piggy publishes to channels and groups.",
            ));
        }
        Ok(chat)
    }

    async fn member(&self, chat: &Chat, me: &Me) -> Result<Reply, Failure> {
        let body = json!({ "chat_id": chat.id, "user_id": me.id });
        let request = self.request("getChatMember", fields(body), &[]).await?;
        check(&self.send(request).await?, false)
    }

    /// Publishes the next post. Its images and videos go along with it, because Telegram takes them only that way.
    pub async fn create(&self, submission: &Submission) -> Result<Part, Failure> {
        let before = submission.parts.last();
        let segment = submission.segments.get(submission.parts.len());
        let segment = segment.ok_or_else(nonsense)?;
        if before.is_some() {
            // A chat takes about one message per second. https://core.telegram.org/bots/faq#broadcasting-to-users
            tokio::time::sleep(self.services.options.message_pause).await;
        }
        let (method, mut body) = message(segment, &submission.settings);
        if let Some(before) = before {
            let before = before.parse().ok().filter(|id: &i64| *id > 0);
            let before = before.ok_or_else(|| Failure::refused(NO_ID_YET))?;
            body.insert("reply_parameters".into(), json!({ "message_id": before }));
        }
        let mut chat = self.login.chat;
        let is_album = segment.media.len() > 1;
        if is_album {
            chat = self.check_chat().await?;
        }
        let start = Instant::now();
        let mut has_moved = false;
        loop {
            body.insert("chat_id".into(), chat.into());
            let request = self.request(method, body.clone(), &segment.media).await?;
            let answer = match self.send(request).await {
                Ok(answer) => check(&answer, is_album),
                Err(failure) => Err(failure),
            };
            match answer {
                Ok(Reply::Result(result)) => return read_message(result, segment.media.len()),
                Ok(Reply::Moved(id)) if !has_moved => {
                    has_moved = true;
                    chat = id;
                }
                Ok(Reply::Moved(_)) => return Err(nonsense()),
                // Nobody would send the rest of a thread later.
                Err(failure) => match failure.retry_at() {
                    Some(at) if before.is_some() && is_soon(at, start) => {
                        let wait = (at - unix_now()).max(0) as u64;
                        tokio::time::sleep(Duration::from_secs(wait)).await;
                    }
                    _ => return Err(failure),
                },
            }
        }
    }

    /// Finds what is wrong with the login or the chat before an album is sent, because after that nobody knows how
    /// much of it is out. Returns the id that the chat has now.
    async fn check_chat(&self) -> Result<i64, Failure> {
        let check = async {
            let me: Me = self.get("getMe", Map::new()).await?;
            self.look_at(&self.login.chat.to_string(), &me).await
        };
        match check.await {
            Ok((_, chat, _)) => Ok(chat.id),
            // Whatever happened to the question, the album is still here.
            Err(failure) if failure.cause == Cause::Unclear => {
                Err(Failure::new(Cause::Unreachable, failure.message))
            }
            Err(failure) => Err(failure),
        }
    }

    async fn get<T: DeserializeOwned>(
        &self,
        method: &str,
        body: Map<String, Value>,
    ) -> Result<T, Failure> {
        let request = self.request(method, body, &[]).await?;
        match check(&self.send(request).await?, false)? {
            Reply::Result(result) => read(result),
            Reply::Moved(_) => Err(nonsense()),
        }
    }

    /// With files, it is a form instead of JSON.
    async fn request(
        &self,
        method: &str,
        body: Map<String, Value>,
        files: &[Media],
    ) -> Result<RequestBuilder, Failure> {
        let options = &self.services.options;
        let mut url = options.telegram_api.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            let bot = format!("bot{}", self.login.token.0);
            path.pop_if_empty().extend([&bot, method]);
        }
        let request = self.services.http.without_key(Method::POST, url).await?;
        if files.is_empty() {
            let request = request.header(CONTENT_TYPE, "application/json");
            let request = request.body(Value::Object(body).to_string());
            return Ok(request.timeout(options.answer_timeout));
        }
        let mut form = multipart::Form::new();
        for (name, value) in body {
            let text = match value {
                Value::String(text) => text,
                other => other.to_string(),
            };
            form = form.text(name, text);
        }
        for (index, media) in files.iter().enumerate() {
            let file = &media.local;
            let body = http::read(file, 0, file.size).await?;
            let part = FormPart::stream_with_length(body, file.size).file_name(file.name.clone());
            let part = part.mime_str(&file.mime).map_err(|_| nonsense())?;
            let name = match files {
                [_] => kind(media).to_owned(),
                _ => attachment(index),
            };
            form = form.part(name, part);
        }
        let size = files.iter().map(|media| media.local.size).sum();
        let timeout = options.answer_timeout + http::upload_time(size);
        Ok(request.timeout(timeout).multipart(form))
    }

    async fn send(&self, request: RequestBuilder) -> Result<http::Answer, Failure> {
        // The part before the colon is the id of the bot, which everybody can see.
        let secret = self.login.token.0.split(':').next_back();
        let secret = ApiKey(secret.unwrap_or_default().to_owned());
        http::exchange(NAME, &secret, request).await
    }
}

/// Whether a thread can wait until then.
fn is_soon(at: i64, start: Instant) -> bool {
    let wait = Duration::from_secs((at - unix_now()).max(0) as u64);
    start.elapsed() + wait <= PATIENCE
}

fn fields(body: Value) -> Map<String, Value> {
    match body {
        Value::Object(fields) => fields,
        _ => Map::new(),
    }
}

/// The method that publishes a post, and what it needs besides the chat and the files.
fn message(segment: &Segment, settings: &Map<String, Value>) -> (&'static str, Map<String, Value>) {
    let is_set = |name| settings.get(name) == Some(&Value::Bool(true));
    let text = &segment.text;
    let describe = |media: &Media| {
        let mut fields = Map::new();
        if media.is_video {
            fields.insert("supports_streaming".into(), true.into());
        }
        if is_set("has_spoiler") {
            fields.insert("has_spoiler".into(), true.into());
        }
        fields
    };
    let (method, mut body) = match &segment.media[..] {
        [] => {
            let mut body = fields(json!({ "text": text }));
            if is_set("disable_link_preview") {
                let options = json!({ "is_disabled": true });
                body.insert("link_preview_options".into(), options);
            }
            ("sendMessage", body)
        }
        [media] => {
            let mut body = describe(media);
            body.insert("caption".into(), json!(text));
            let method = if media.is_video {
                "sendVideo"
            } else {
                "sendPhoto"
            };
            (method, body)
        }
        album => {
            let items = album.iter().enumerate().map(|(index, media)| {
                let mut item = describe(media);
                item.insert("type".into(), kind(media).into());
                let file = format!("attach://{}", attachment(index));
                item.insert("media".into(), file.into());
                // Telegram shows a text below the whole album if only one item has one.
                if index == 0 {
                    item.insert("caption".into(), json!(text));
                }
                Value::Object(item)
            });
            let items: Vec<Value> = items.collect();
            ("sendMediaGroup", fields(json!({ "media": items })))
        }
    };
    if is_set("disable_notification") {
        body.insert("disable_notification".into(), true.into());
    }
    (method, body)
}

fn kind(media: &Media) -> &'static str {
    if media.is_video { "video" } else { "photo" }
}

/// What a file of an album is called in the request.
fn attachment(index: usize) -> String {
    format!("file{index}")
}

/// The first message that Telegram has sent for this many files. Links lead to that one.
fn read_message(result: Value, files: usize) -> Result<Part, Failure> {
    let mut messages: Vec<Message> = match files {
        0 | 1 => vec![read(result)?],
        _ => read(result)?,
    };
    if messages.len() != files.max(1) {
        return Err(nonsense());
    }
    let first = messages.swap_remove(0);
    Ok(Part {
        id: first.message_id.to_string(),
        url: first.url(),
        at: first.date,
    })
}

impl Chat {
    fn is_channel(&self) -> bool {
        self.kind == "channel"
    }

    /// Not a chat with a person.
    fn can_be_used(&self) -> bool {
        matches!(&*self.kind, "channel" | "group" | "supergroup")
    }

    fn name(&self) -> String {
        let name = self.title.as_ref().or(self.username.as_ref());
        name.cloned().unwrap_or_else(|| self.id.to_string())
    }
}

impl Member {
    /// Whether the bot may write in the chat. Returns what the user should know.
    fn check(&self, chat: &Chat, me: &Me) -> Result<Option<String>, Failure> {
        let (bot, name) = (&me.username, chat.name());
        let rights = match &*self.status {
            "creator" => return Ok(None),
            "administrator" if !chat.is_channel() || self.can_post_messages == Some(true) => {
                return Ok(None);
            }
            _ if chat.is_channel() => {
                return Err(no_access(format!(
                    "The bot @{bot} may not publish in {name}. Make it an administrator of the channel who can post messages."
                )));
            }
            "member" => &chat.permissions,
            "restricted" if self.is_member != Some(false) => &self.rights,
            _ => {
                return Err(no_access(format!(
                    "The bot @{bot} is not in {name}. Add it to the group."
                )));
            }
        };
        if rights.can_send_messages == Some(false) {
            return Err(no_access(format!(
                "The bot @{bot} may not write in {name}. Let its members send messages, or make the bot an administrator."
            )));
        }
        let missing = match (rights.can_send_photos, rights.can_send_videos) {
            (Some(false), Some(false)) => "images and videos",
            (Some(false), _) => "images",
            (_, Some(false)) => "videos",
            _ => return Ok(None),
        };
        Ok(Some(format!(
            "The members of this group may not send {missing}, so Telegram refuses posts with them. Make the bot @{bot} an administrator, and then test the connection."
        )))
    }
}

/// The user can change that in Telegram, and test the connection after that.
fn no_access(message: String) -> Failure {
    Failure::new(Cause::Unauthorized, message)
}

impl Message {
    /// `None` for a small group, because its messages have no links, and for a message that has no id yet.
    fn url(&self) -> Option<String> {
        let id = Some(self.message_id).filter(|id| *id > 0)?;
        if let Some(name) = &self.chat.username {
            return Some(format!("https://t.me/{name}/{id}"));
        }
        let chat = Some(FIRST_CHANNEL - self.chat.id).filter(|chat| *chat > 0)?;
        Some(format!("https://t.me/c/{chat}/{id}"))
    }
}

/// What became of a request. Only an error that Telegram explains says that it did nothing, and it says the same if some
/// of the messages of an album are out, and others are not.
fn check(answer: &http::Answer, is_album: bool) -> Result<Reply, Failure> {
    let status = answer.status;
    let mut body: Value = serde_json::from_str(&answer.body).unwrap_or_default();
    if status.is_success() && body["ok"] == true {
        return Ok(Reply::Result(body["result"].take()));
    }
    let refusal = Refusal::deserialize(body).ok();
    let is_real = |refusal: &Refusal| !refusal.ok && refusal.error_code == status.as_u16();
    let Some(refusal) = refusal.filter(is_real) else {
        if status == StatusCode::PAYLOAD_TOO_LARGE {
            // Whoever says that has not even read the request.
            return Err(Failure::refused(format!(
                "Telegram refused this: {status}."
            )));
        }
        return Err(answer.trouble(NAME).unwrap_or_else(nonsense));
    };
    if let Some(id) = refusal.parameters.migrate_to_chat_id {
        return match id < FIRST_CHANNEL {
            true => Ok(Reply::Moved(id)),
            false => Err(nonsense()),
        };
    }
    let description = http::shorten(&refusal.description);
    let message = format!(
        "Telegram refused this: {}.",
        description.trim_end_matches('.')
    );
    let failure = match status {
        StatusCode::UNAUTHORIZED => Failure::unauthorized(NAME, SECRET),
        StatusCode::TOO_MANY_REQUESTS => {
            let wait = refusal.parameters.retry_after;
            let wait = wait.map(|seconds| seconds.clamp(1, http::LONGEST_WAIT));
            let wait = wait.unwrap_or_else(|| http::wait(&answer.headers));
            Failure::limited(NAME, unix_now() + wait)
        }
        StatusCode::FORBIDDEN => no_access(format!(
            "{message} Let the bot write in the chat again, and then test the connection in the settings of Piggy."
        )),
        _ => answer
            .trouble(NAME)
            .unwrap_or_else(|| Failure::refused(message)),
    };
    Err(match is_album {
        true => Failure {
            cause: Cause::Unclear,
            ..failure
        },
        false => failure,
    })
}

fn read<T: DeserializeOwned>(answer: Value) -> Result<T, Failure> {
    serde_json::from_value(answer).map_err(|_| nonsense())
}

fn nonsense() -> Failure {
    Failure::unclear("Telegram gave an answer that makes no sense.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_name_a_chat_in_many_ways() {
        for (text, chat) in [
            ("@acmenews", Ok("@acmenews")),
            (" acme_News1 ", Ok("@acme_News1")),
            ("t.me/acmenews", Ok("@acmenews")),
            ("https://t.me/acmenews/12?single", Ok("@acmenews")),
            ("https://t.me/s/acmenews", Ok("@acmenews")),
            ("http://telegram.me/acmenews/", Ok("@acmenews")),
            ("https://t.me/c/1234567890/45", Ok("-1001234567890")),
            ("-1001234567890", Ok("-1001234567890")),
            ("-4567", Ok("-4567")),
            // The id of a person.
            ("4567", Err(NO_CHAT)),
            ("", Err(NO_CHAT)),
            ("@", Err(NO_CHAT)),
            ("Acme News", Err(NO_CHAT)),
            ("https://t.me/", Err(NO_CHAT)),
            ("https://t.me/c/acme/1", Err(NO_CHAT)),
            ("https://example.com/acmenews", Err(NO_CHAT)),
            ("https://t.me/+AbCdEf", Err(INVITATION)),
            ("t.me/joinchat/AbCdEf", Err(INVITATION)),
        ] {
            assert_eq!(chat_of(text), chat.map(str::to_owned), "{text}");
        }
    }

    #[test]
    fn only_a_token_gets_into_an_address() {
        let is_token = |text: &str| token(&ApiKey(text.into())).is_ok();
        assert!(is_token(" 123456:ABC-DEF_ghi \n"));
        for text in [
            "",
            "123456",
            "123456:",
            ":ABC",
            "bot1:ABC",
            "1:A/../getMe",
            "1:A?b",
            "1:A B",
        ] {
            assert!(!is_token(text), "{text}");
        }
    }
}
