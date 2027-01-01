//! Telegram: <https://core.telegram.org/bots/api>. A bot of the user writes into a channel or a group.
//!
//! Telegram has no key that keeps it from taking a message twice, and a bot cannot see what it has sent. So nothing is
//! sent again unless Telegram certainly did not take it. Without a clear answer, the user has to look.
//!
//! The docs do not say when it is certain, but the source does: <https://github.com/tdlib/telegram-bot-api>. The server
//! begins with a request when it has all of it (`HttpConnectionBase::loop`), and explains every error (`JsonQueryError`).
//!
//! The token is a part of every address. So no address may get into an error or a log.

use std::time::Duration;

use piggy_rules::Service;
use reqwest::{Method, RequestBuilder, StatusCode, header::CONTENT_TYPE, multipart};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use super::{Names, Part};
use crate::{
    channel::{Channel, Reminders, State, Stored},
    services::{
        ApiKey, Cause, Created, Failure, Media, Segment, Services, Submission,
        http::{self, Unread},
    },
    time::unix_now,
};

/// In the catalog.
pub const PLATFORM: &str = "telegram";
const NAME: &str = "Telegram";
const SECRET: &str = "bot token";
/// How many updates Telegram gives at once: the oldest ones.
const MAX_UPDATES: usize = 100;
/// The ids of channels and large groups start here, and go down. Links have them without this.
/// <https://core.telegram.org/api/bots/ids>
const FIRST_CHANNEL: i64 = -1_000_000_000_000;

const NO_CHAT: &str = "Enter the @username of the channel or group, such as @acmenews, or the link to one of its posts. If it is private and has no posts yet, let Piggy find it.";
const NO_ID_YET: &str =
    "Telegram still works on the video of the post before, so nothing can answer that one yet.";
const INVITATION: &str = "A link with an invitation does not say which chat it is for. Let Piggy find the chat, or enter the link to one of its posts.";
const TOPIC: &str = "Piggy cannot publish to a specific Telegram topic or thread. To publish to the group, enter its @username or ID, or let Piggy find it.";
const COMMENT: &str = "Piggy cannot comment on a Telegram post. To publish to a channel or group, enter its @username or ID.";
const DIRECT: &str = "Piggy cannot send a direct message to a Telegram channel. To publish to the channel, enter its @username or ID.";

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
    /// The id when it was connected. A group gets another one when it becomes a supergroup, see [`Telegram::current`].
    pub chat: i64,
}

pub struct Telegram<'a> {
    pub services: &'a Services,
    pub login: Login,
}

/// The chats that the user can choose.
#[derive(Serialize)]
pub struct Chats {
    chats: Vec<Found>,
    /// Whether Telegram has told everything that it knows.
    is_all: bool,
}

#[derive(Serialize)]
struct Found {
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
    #[serde(default)]
    is_forum: bool,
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

/// The kinds of files that a bot may not send into a group.
#[derive(Clone, Copy, Default)]
struct Missing {
    images: bool,
    videos: bool,
}

/// The login that the user entered, if it works, and the channel for the chat. See [`super::connect`] for `known`.
pub async fn connect(
    services: &Services,
    form: Form,
    known: &[(Option<super::Login>, Stored)],
) -> Result<(Login, Stored), Failure> {
    let token = token(&form.token)?;
    let (chat, from_message) = chat_of(&form.chat).map_err(Failure::refused)?;
    let login = Login {
        token,
        bot: String::new(),
        chat: 0,
    };
    let mut telegram = Telegram { services, login };
    let me = telegram.me().await.map_err(new_login)?;
    let (chat, missing) = telegram.look_at(&chat, &me).await?;
    // A topic link looks exactly like a message link in a forum.
    if chat.is_forum && from_message {
        return Err(Failure::refused(TOPIC));
    }
    telegram.login.chat = telegram.first_id(&chat, known).await?;
    let stored = telegram.store(chat, missing.note(&me));
    telegram.login.bot = me.username;
    Ok((telegram.login, stored))
}

/// The channels and groups in which something happened that the bot got to know during the last 24 hours, such as that
/// somebody added it. The newest one comes first.
pub async fn find_chats(services: &Services, search: &Search) -> Result<Chats, Failure> {
    let login = Login {
        token: token(&search.token)?,
        bot: String::new(),
        chat: 0,
    };
    let telegram = Telegram { services, login };
    // Without an offset, Telegram still has all of this for another program that asks. A list of the kinds of updates
    // would stay in use after this request.
    let request = telegram.question("getUpdates", Map::new()).await?;
    let answer = telegram.send(request).await?;
    if answer.status == StatusCode::CONFLICT {
        return Err(Failure::refused(
            "Another program gets the messages of this bot, so Piggy cannot look for its chats. Enter the @username of the chat or the link to one of its posts, or make a bot that only Piggy uses.",
        ));
    }
    let Reply::Result(updates) = check(&answer, false).map_err(new_login)? else {
        return Err(nonsense());
    };
    let updates: Vec<Map<String, Value>> = read(updates)?;
    let is_all = updates.len() < MAX_UPDATES;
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
    Ok(Chats {
        chats: found.collect(),
        is_all,
    })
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

/// What the API takes for a chat (`@name` or an id), and whether it came from a message link.
fn chat_of(text: &str) -> Result<(String, bool), &'static str> {
    let text = text.trim();
    let plain = text.split_once("://").map_or(text, |(_, rest)| rest);
    let sites = ["t.me/", "telegram.me/", "www.t.me/"];
    let path = sites.iter().find_map(|site| plain.strip_prefix(site));
    let (name, from_message) = if let Some(link) = path {
        let link = link.split_once('#').map_or(link, |(link, _)| link);
        let (path, query) = link.split_once('?').unwrap_or((link, ""));
        let mut parts = path.split('/');
        let first = parts.next().ok_or(NO_CHAT)?;
        if first == "joinchat" || first.starts_with('+') {
            return Err(INVITATION);
        }
        // A private chat (c) or a web preview (s).
        let name = match first {
            "c" | "s" => parts.next().ok_or(NO_CHAT)?,
            name => name,
        };
        // <https://core.telegram.org/api/links#message-links>
        for (key, _) in url::form_urlencoded::parse(query.as_bytes()) {
            match key.as_ref() {
                "thread" => return Err(TOPIC),
                "comment" => return Err(COMMENT),
                "direct" => return Err(DIRECT),
                _ => {}
            }
        }
        // The thread id can also precede the message id.
        let is_id = |part: &str| part.parse::<u64>().is_ok();
        let from_message = parts.next().is_some_and(is_id);
        if from_message && parts.next().is_some_and(is_id) {
            return Err(TOPIC);
        }
        if first == "c" {
            let id: i64 = name.parse().map_err(|_| NO_CHAT)?;
            let chat = FIRST_CHANNEL.checked_sub(id).ok_or(NO_CHAT)?;
            return Ok((chat.to_string(), from_message));
        }
        (name, from_message)
    } else {
        (text.strip_prefix('@').unwrap_or(text), false)
    };
    if path.is_none() && name.parse::<i64>().is_ok_and(|id| id < 0) {
        return Ok((name.to_owned(), false));
    }
    let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let is_name = name.starts_with(|first: char| first.is_ascii_alphabetic());
    if is_name && name.bytes().all(is_fine) {
        Ok((format!("@{name}"), from_message))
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
    pub async fn channel(&self, known: &Stored) -> Result<Stored, Failure> {
        let me = self.me().await?;
        let (chat, missing) = self.look_at(&self.current(known).to_string(), &me).await?;
        Ok(self.store(chat, missing.note(&me)))
    }

    fn store(&self, chat: Chat, note: Option<String>) -> Stored {
        let first = self.login.chat;
        let Names { name, handle } = chat.names();
        Stored {
            remote_id: remote_id(first),
            organization: (chat.id != first).then(|| chat.id.to_string()),
            channel: Channel {
                service: Service::Direct,
                platform: PLATFORM.into(),
                name,
                handle,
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
        }
    }

    /// The id that the chat has now.
    fn current(&self, channel: &Stored) -> i64 {
        let moved = channel.organization.as_deref();
        let moved = moved.and_then(|id| id.parse().ok());
        moved.unwrap_or(self.login.chat)
    }

    /// The id that Piggy knows a chat by, which is an older one if it was a small group before. Otherwise the same group
    /// would be two channels, and a post could go out twice.
    async fn first_id(
        &self,
        chat: &Chat,
        known: &[(Option<super::Login>, Stored)],
    ) -> Result<i64, Failure> {
        let id = chat.id.to_string();
        if known
            .iter()
            .any(|(_, stored)| stored.remote_id == remote_id(chat.id))
        {
            return Ok(chat.id);
        }
        for (login, stored) in known {
            let first = stored.remote_id.strip_prefix(PLATFORM);
            let Some(first) = first.and_then(|first| first.trim_start().parse().ok()) else {
                continue;
            };
            let is_it = match (&stored.organization, login) {
                (Some(now), _) => *now == id,
                (None, _) if !chat.is_large_group() => false,
                // It can have happened since Piggy wrote to it for the last time.
                _ if self.moved_to(first).await? == Some(chat.id) => true,
                // Another bot does not have to know the group from before.
                (None, Some(super::Login::Telegram(login))) => {
                    let (services, login) = (self.services, login.clone());
                    let before = Telegram { services, login };
                    before.moved_to(first).await? == Some(chat.id)
                }
                _ => false,
            };
            if is_it {
                return Ok(first);
            }
        }
        Ok(chat.id)
    }

    async fn me(&self) -> Result<Me, Failure> {
        self.get("getMe", Map::new()).await
    }

    /// What a chat is now, and what the bot may not send there. Fails if it may not write there at all.
    async fn look_at(&self, chat: &str, me: &Me) -> Result<(Chat, Missing), Failure> {
        let mut chat = self.chat(chat).await?;
        // For the other methods, it just looks as if the bot had left.
        if chat.is_small_group()
            && let Some(id) = self.moved_to(chat.id).await?
        {
            chat = self.chat(&id.to_string()).await?;
        }
        let body = json!({ "chat_id": chat.id, "user_id": me.id });
        let member: Member = self.get("getChatMember", fields(body)).await?;
        let missing = member.check(&chat, me)?;
        Ok((chat, missing))
    }

    /// The id that a small group has now, if it became a supergroup. Of the methods that change nothing, only this one
    /// says it.
    async fn moved_to(&self, group: i64) -> Result<Option<i64>, Failure> {
        if group <= FIRST_CHANNEL {
            return Ok(None);
        }
        let body = fields(json!({ "chat_id": group }));
        let request = self.question("getChatMemberCount", body).await?;
        match check(&self.send(request).await?, false) {
            Ok(Reply::Moved(id)) => Ok(Some(id)),
            Ok(Reply::Result(_)) => Ok(None),
            // The bot is not in the group any more.
            Err(failure) if matches!(failure.cause, Cause::Refused | Cause::Unauthorized) => {
                Ok(None)
            }
            Err(failure) => Err(failure),
        }
    }

    async fn chat(&self, id: &str) -> Result<Chat, Failure> {
        let chat = self.get("getChat", fields(json!({ "chat_id": id }))).await;
        let chat: Chat = chat.map_err(|failure| match failure.cause {
            Cause::Refused => Failure::refused(format!(
                "Telegram does not show this chat to the bot. Make sure that it is the right chat, and that the bot is in it. {}",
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

    /// Publishes the next post. Its images and videos go along with it, because Telegram takes them only that way.
    pub async fn create(
        &self,
        submission: &Submission,
        may_go: impl Future<Output = Result<(), Failure>>,
    ) -> Result<Created, Failure> {
        let left = submission.time_left()?;
        let segment = submission.segments.get(submission.parts.len());
        let segment = segment.ok_or_else(nonsense)?;
        let files = &segment.media[..];
        let chat = self.current(&submission.channel);
        let (method, mut body) = message(segment, &submission.settings);
        body.insert("chat_id".into(), chat.into());
        if let Some(before) = submission.parts.last() {
            let before = before.parse().ok().filter(|id: &i64| *id > 0);
            let before = before.ok_or_else(|| Failure::refused(NO_ID_YET))?;
            body.insert("reply_parameters".into(), json!({ "message_id": before }));
        }
        let unread = Unread::default();
        let request = if files.is_empty() {
            self.question(method, body).await?
        } else {
            self.form(method, body, files, left, &unread).await?
        };
        // It can take a while to open the files.
        may_go.await?;
        let answer = self.send(request).await;
        match answer.and_then(|answer| check(&answer, files.len() > 1)) {
            Ok(Reply::Result(result)) => {
                let message = read_message(result, files.len())?;
                let part = Part {
                    id: message.message_id.to_string(),
                    url: message.url(),
                    at: message.date,
                };
                Ok(Created::Out(vec![part], Some(message.chat.names())))
            }
            Ok(Reply::Moved(id)) if chat > FIRST_CHANNEL => Ok(Created::Moved(id.to_string())),
            Ok(Reply::Moved(_)) => Err(nonsense()),
            Err(failure) => Err(unread.explain(failure)),
        }
    }

    /// Finds what is wrong with the login or the chat before anything is out. After that, nobody knows how much of an
    /// album is, and the rest of a thread would be missing.
    pub async fn check(
        &self,
        channel: &Stored,
        segments: &[Segment],
    ) -> Result<Option<String>, Failure> {
        let files: Vec<&Media> = segments.iter().flat_map(|one| &one.media).collect();
        // Telegram answers clearly if it does not want a single message.
        if files.is_empty() || (files.len() == 1 && segments.len() == 1) {
            return Ok(None);
        }
        let current = self.current(channel);
        let me = self.me().await?;
        let (chat, missing) = self.look_at(&current.to_string(), &me).await?;
        let is_missing = |file: &&Media| match file.is_video {
            true => missing.videos,
            false => missing.images,
        };
        if files.iter().any(is_missing)
            && let Some(note) = missing.note(&me)
        {
            return Err(Failure::refused(note));
        }
        Ok((chat.id != current).then(|| chat.id.to_string()))
    }

    async fn get<T: DeserializeOwned>(
        &self,
        method: &str,
        body: Map<String, Value>,
    ) -> Result<T, Failure> {
        let request = self.question(method, body).await?;
        match check(&self.send(request).await?, false)? {
            Reply::Result(result) => read(result),
            Reply::Moved(_) => Err(nonsense()),
        }
    }

    async fn request(&self, method: &str) -> Result<RequestBuilder, Failure> {
        let mut url = self.services.options.telegram_api.clone();
        if let Ok(mut path) = url.path_segments_mut() {
            let bot = format!("bot{}", self.login.token.0);
            path.pop_if_empty().extend([&bot, method]);
        }
        self.services.http.without_key(Method::POST, url).await
    }

    /// A request without files.
    async fn question(
        &self,
        method: &str,
        body: Map<String, Value>,
    ) -> Result<RequestBuilder, Failure> {
        let request = self.request(method).await?;
        let request = request.header(CONTENT_TYPE, "application/json");
        let request = request.body(Value::Object(body).to_string());
        Ok(request.timeout(self.services.options.answer_timeout))
    }

    /// A request with files. It does not take longer than what is `left`.
    async fn form(
        &self,
        method: &str,
        body: Map<String, Value>,
        files: &[Media],
        left: Duration,
        unread: &Unread,
    ) -> Result<RequestBuilder, Failure> {
        let mut form = multipart::Form::new();
        for (name, value) in body {
            let text = match value {
                Value::String(text) => text,
                other => other.to_string(),
            };
            form = form.text(name, text);
        }
        for (index, media) in files.iter().enumerate() {
            let name = match files {
                [_] => kind(media).to_owned(),
                _ => attachment(index),
            };
            form = form.part(name, unread.part(&media.local).await?);
        }
        let size = files.iter().map(|media| media.local.size).sum();
        let timeout = http::time_for(size, left, self.services.options.answer_timeout);
        let request = self.request(method).await?;
        Ok(request.timeout(timeout).multipart(form))
    }

    async fn send(&self, request: RequestBuilder) -> Result<http::Answer, Failure> {
        // The part before the colon is the id of the bot, which everybody can see.
        let secret = self.login.token.0.split(':').next_back();
        let secret = ApiKey(secret.unwrap_or_default().to_owned());
        http::exchange(NAME, &[&secret], request).await
    }
}

/// How the database names a chat, by the first id that Piggy knew it by.
fn remote_id(first: i64) -> String {
    format!("{PLATFORM} {first}")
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
fn read_message(result: Value, files: usize) -> Result<Message, Failure> {
    let mut messages: Vec<Message> = match files {
        0 | 1 => vec![read(result)?],
        _ => read(result)?,
    };
    if messages.len() != files.max(1) {
        return Err(nonsense());
    }
    Ok(messages.swap_remove(0))
}

impl Chat {
    fn is_channel(&self) -> bool {
        self.kind == "channel"
    }

    /// Not a chat with a person.
    fn can_be_used(&self) -> bool {
        matches!(&*self.kind, "channel" | "group" | "supergroup")
    }

    /// Such a group gets another id when it becomes a supergroup.
    fn is_small_group(&self) -> bool {
        self.kind == "group"
    }

    fn is_large_group(&self) -> bool {
        self.kind == "supergroup"
    }

    fn name(&self) -> String {
        let name = self.title.as_ref().or(self.username.as_ref());
        name.cloned().unwrap_or_else(|| self.id.to_string())
    }

    fn names(&self) -> Names {
        Names {
            name: self.name(),
            handle: self.username.clone(),
        }
    }
}

impl Member {
    /// Whether the bot may write in the chat. Returns what it may not send there.
    fn check(&self, chat: &Chat, me: &Me) -> Result<Missing, Failure> {
        let (bot, name) = (&me.username, chat.name());
        let rights = match &*self.status {
            "creator" => return Ok(Missing::default()),
            "administrator" if !chat.is_channel() || self.can_post_messages == Some(true) => {
                return Ok(Missing::default());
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
        Ok(Missing {
            images: rights.can_send_photos == Some(false),
            videos: rights.can_send_videos == Some(false),
        })
    }
}

impl Missing {
    /// What the user should know about it.
    fn note(self, me: &Me) -> Option<String> {
        let missing = match (self.images, self.videos) {
            (true, true) => "images and videos",
            (true, false) => "images",
            (false, true) => "videos",
            (false, false) => return None,
        };
        Some(format!(
            "The members of this group may not send {missing}, so Telegram refuses posts with them. Make the bot @{} an administrator, and then test the connection.",
            me.username
        ))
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
    if status == StatusCode::PAYLOAD_TOO_LARGE {
        // Whoever says that has not even read the request, whatever else is in the answer.
        return Err(Failure::refused(
            "Telegram refused this, because the files are too large.",
        ));
    }
    let refusal = Refusal::deserialize(body).ok();
    let is_real = |refusal: &Refusal| !refusal.ok && refusal.error_code == status.as_u16();
    let Some(refusal) = refusal.filter(is_real) else {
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
            ("https://t.me/acmenews/12/#?thread=5", Ok("@acmenews")),
            ("https://t.me/s/acmenews", Ok("@acmenews")),
            ("https://t.me/s/acmenews/12/", Ok("@acmenews")),
            ("http://telegram.me/acmenews/", Ok("@acmenews")),
            ("https://t.me/c/1234567890/45", Ok("-1001234567890")),
            ("t.me/c/1234567890/45/?single", Ok("-1001234567890")),
            ("https://t.me/acmenews/5/12", Err(TOPIC)),
            ("https://t.me/c/1234567890/5/45/?single", Err(TOPIC)),
            ("t.me/acmenews/12?single&thread=5", Err(TOPIC)),
            ("t.me/c/1234567890/45?thread=5", Err(TOPIC)),
            ("t.me/acmenews/12?comment=5", Err(COMMENT)),
            ("t.me/c/1234567890/45?single&comment=5", Err(COMMENT)),
            ("https://t.me/acmenews?direct", Err(DIRECT)),
            ("-1001234567890", Ok("-1001234567890")),
            ("-4567", Ok("-4567")),
            ("@-4567", Ok("-4567")),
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
            let result = chat_of(text).map(|(chat, _)| chat);
            assert_eq!(result, chat.map(str::to_owned), "{text}");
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
