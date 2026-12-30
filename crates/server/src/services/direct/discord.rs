//! Discord: <https://docs.discord.com/developers/reference>. A bot of the user writes into a channel of a server.
//!
//! For a few minutes, Discord does not publish anything twice that comes with the same nonce. That is not long enough to
//! rely on it. So Piggy looks for a post that got no clear answer among the messages of the channel, and the bot has to be
//! allowed to read them.

use std::{fmt::Display, time::Duration};

use piggy_rules::Service;
use reqwest::{
    Method, RequestBuilder, StatusCode,
    header::{CONTENT_TYPE, USER_AGENT},
    multipart::{self, Part as FormPart},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use url::Url;

use super::{EARLY, LATE, Part, Posted, Posts};
use crate::{
    channel::{Channel, Reminders, State, Stored},
    delivery::Attempt,
    id::Id,
    services::{
        ApiKey, Cause, Created, Failure, Media, Segment, Services, Submission,
        http::{self, Unread},
    },
    time::unix_now,
};

/// In the catalog.
pub const PLATFORM: &str = "discord";
const NAME: &str = "Discord";
const SECRET: &str = "bot token";
/// Where people see the posts.
const SITE: &str = "https://discord.com";
/// Discord wants an address and a version: <https://docs.discord.com/developers/reference#user-agent>. The address says
/// nothing about who uses this Piggy.
const AGENT: &str = concat!(
    "DiscordBot (https://example.com/piggy, ",
    env!("CARGO_PKG_VERSION"),
    ")"
);

/// <https://docs.discord.com/developers/topics/permissions#permissions-bitwise-permission-flags>
const ADMINISTRATOR: u128 = 1 << 3;
const VIEW_CHANNEL: u128 = 1 << 10;
const SEND_MESSAGES: u128 = 1 << 11;
const EMBED_LINKS: u128 = 1 << 14;
const ATTACH_FILES: u128 = 1 << 15;
const READ_HISTORY: u128 = 1 << 16;
/// What nothing works without, as Discord calls it in its settings. A post of a thread answers the one before, and that
/// takes the history too.
const NEEDED: [(u128, &str); 3] = [
    (VIEW_CHANNEL, "View Channel"),
    (SEND_MESSAGES, "Send Messages"),
    (READ_HISTORY, "Read Message History"),
];

/// <https://docs.discord.com/developers/resources/channel#channel-object-channel-types>
const TEXT_CHANNEL: u8 = 0;
const ANNOUNCEMENT_CHANNEL: u8 = 5;

/// The kinds of messages that somebody wrote. With others, Discord says in the name of a bot that it joined the server,
/// for example: <https://docs.discord.com/developers/resources/message#message-object-message-types>
const PLAIN_MESSAGE: u8 = 0;
const REPLY: u8 = 19;

/// <https://docs.discord.com/developers/resources/message#message-object-message-flags>
const SUPPRESS_EMBEDS: u32 = 1 << 2;
const SUPPRESS_NOTIFICATIONS: u32 = 1 << 12;

/// <https://docs.discord.com/developers/topics/opcodes-and-status-codes#json>
const UNKNOWN_CHANNEL: i64 = 10_003;
const UNKNOWN_SERVER: i64 = 10_004;
const UNKNOWN_MESSAGE: i64 = 10_008;
const MISSING_ACCESS: i64 = 50_001;
const MISSING_PERMISSIONS: i64 = 50_013;

/// When the ids of Discord begin, in Unix milliseconds: <https://docs.discord.com/developers/reference#snowflakes>
const EPOCH: u64 = 1_420_070_400_000;
/// How many messages Discord lists at once.
const PAGE: usize = 100;
/// How many times Piggy asks for older messages before it leaves the question to the user.
const MAX_PAGES: usize = 10;
/// How far from an attempt its messages can be, in seconds, before or after it. No clock is more wrong than this, not
/// even one with another idea of summer time.
const FARTHEST: i64 = 60 * 60 + LATE;
/// In seconds. When Discord wants a pause that is not longer than this between two questions, Piggy just waits for it.
const SHORT_PAUSE: i64 = 10;
/// How many servers Piggy looks at for channels. A bot that somebody made for Piggy is in one or two.
const MAX_SERVERS: usize = 20;

const NO_CHANNEL: &str = "Enter the link to the channel. In Discord, right-click the channel and choose “Copy Link”. It looks like https://discord.com/channels/123/456.";
const NOT_VISIBLE: &str = "The bot cannot see this channel on Discord. Check that the channel is still there, and that the bot is on its server. A private channel has to let the bot in, too.";
/// What follows if the user can do something about it on Discord, and the channel is connected.
const THEN_TEST: &str = " Then test the connection in the settings of Piggy.";
const OTHER_KIND: &str =
    "This is not a text or announcement channel of a server, and Piggy publishes only to those.";
const NO_FILES: &str = "The bot may not attach files in this channel on Discord, so posts with images or videos cannot go out. Allow “Attach Files” in the settings of the channel, and then test the connection.";
/// A bot that moderates the server can do that at once. What Discord gives back for a nonce does not have to be there any
/// more either: <https://github.com/discord/discord-api-docs/pull/6647>
const DELETED: &str = "Discord published this, but the message is not there any more, because somebody or another bot has deleted it. Change it, or publish it again in some minutes.";

#[derive(Deserialize)]
pub struct Form {
    token: ApiKey,
    /// To the channel or one of its messages. The id of the channel is enough.
    link: String,
}

/// To find the channels of a bot.
#[derive(Deserialize)]
pub struct Search {
    token: ApiKey,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Login {
    #[serde(serialize_with = "ApiKey::store")]
    token: ApiKey,
    /// The user id of the bot.
    bot_id: String,
    /// The id of the server.
    server: String,
    /// The id of the channel.
    channel: String,
}

impl Login {
    /// To the channel.
    pub fn link(&self) -> String {
        link_to(&self.server, &self.channel)
    }
}

pub struct Discord<'a> {
    pub services: &'a Services,
    pub login: Login,
}

/// The channels that the user can choose.
#[derive(Serialize)]
pub struct Channels {
    channels: Vec<Found>,
    /// Whether Piggy looked at all servers of the bot.
    is_all: bool,
    /// Where the user can add the bot to a server, with the rights that it needs.
    invitation: String,
}

#[derive(Serialize)]
struct Found {
    /// What the form takes.
    link: String,
    name: String,
    server: String,
}

#[derive(Deserialize)]
struct Me {
    id: String,
    username: String,
}

#[derive(Deserialize)]
struct Application {
    id: String,
}

#[derive(Deserialize)]
struct Server {
    id: String,
    name: String,
}

/// A channel of Discord.
#[derive(Deserialize)]
struct Room {
    id: String,
    #[serde(rename = "type")]
    kind: u8,
    /// Missing for a conversation between people.
    guild_id: Option<String>,
    name: Option<String>,
    #[serde(default)]
    position: i64,
    /// The category that it is in.
    parent_id: Option<String>,
}

#[derive(Deserialize)]
struct Permissions {
    /// A number, which can have more bits than JSON can write.
    permissions: String,
}

/// What the bot may do in a channel.
#[derive(Clone, Copy)]
struct Rights(u128);

#[derive(Deserialize)]
struct Message {
    id: String,
    #[serde(rename = "type")]
    kind: u8,
    channel_id: String,
    author: Author,
    #[serde(default)]
    content: String,
    #[serde(default)]
    attachments: Vec<Attachment>,
    message_reference: Option<Reference>,
}

#[derive(Deserialize)]
struct Author {
    id: String,
}

#[derive(Deserialize)]
struct Attachment {
    filename: String,
}

#[derive(Deserialize)]
struct Reference {
    message_id: Option<String>,
}

/// What Discord says if it did not do something.
#[derive(Deserialize)]
struct Refusal {
    message: String,
    /// Missing if there were too many requests.
    code: Option<i64>,
    /// In seconds.
    retry_after: Option<f64>,
    /// What is wrong with each field.
    #[serde(default)]
    errors: Value,
}

/// The login that the user entered, if it works, and the channel for the one on Discord.
pub async fn connect(services: &Services, form: Form) -> Result<(Login, Stored), Failure> {
    let channel = channel_of(&form.link).ok_or_else(|| Failure::refused(NO_CHANNEL))?;
    let mut discord = Discord::new(services, &form.token)?;
    let me = discord.me().await.map_err(new_login)?;
    discord.login.channel = channel;
    discord.login.bot_id = me.id;
    let (server, stored) = discord.load(me.username).await.map_err(not_connected)?;
    discord.login.server = server;
    Ok((discord.login, stored))
}

/// The channels that the bot can see.
pub async fn find_channels(services: &Services, search: &Search) -> Result<Channels, Failure> {
    let discord = Discord::new(services, &search.token)?;
    let application: Application = discord
        .get(&["applications", "@me"])
        .await
        .map_err(new_login)?;
    let servers: Vec<Server> = discord.get(&["users", "@me", "guilds"]).await?;
    let is_all = servers.len() <= MAX_SERVERS;
    let mut channels = Vec::new();
    for server in servers.into_iter().take(MAX_SERVERS) {
        let rooms = discord.rooms(&server.id).await.map_err(not_connected)?;
        let mut usable: Vec<&Room> = rooms.iter().filter(|room| room.can_be_used()).collect();
        // As in Discord: what has no category comes first.
        usable.sort_by_key(|room| (room.category(&rooms).map(Room::place), room.place()));
        channels.extend(usable.into_iter().map(|room| Found {
            link: link_to(&server.id, &room.id),
            name: room.name_among(&rooms),
            server: server.name.clone(),
        }));
    }
    Ok(Channels {
        channels,
        is_all,
        invitation: invitation(&application.id),
    })
}

/// <https://docs.discord.com/developers/topics/oauth2#bot-users>
fn invitation(application: &str) -> String {
    let rights = NEEDED
        .iter()
        .fold(EMBED_LINKS | ATTACH_FILES, |all, (right, _)| all | right);
    format!("{SITE}/oauth2/authorize?client_id={application}&scope=bot&permissions={rights}")
}

fn link_to(server: &str, channel: &str) -> String {
    format!("{SITE}/channels/{server}/{channel}")
}

/// The id of the channel that a person entered, as a link to it or one of its messages, or as the id itself.
fn channel_of(text: &str) -> Option<String> {
    let text = text.trim();
    let plain = text.split_once("://").map_or(text, |(_, rest)| rest);
    let id = match plain.split_once("/channels/") {
        Some((site, path)) => {
            // There are other hosts for the versions of the app that are not finished yet.
            let is_discord = |name| site == name || site.ends_with(&format!(".{name}"));
            if !["discord.com", "discordapp.com"]
                .into_iter()
                .any(is_discord)
            {
                return None;
            }
            path.split(['/', '?', '#']).nth(1)?
        }
        None => text,
    };
    // Anything else would end up in the address of a request.
    let id: u64 = id.parse().ok()?;
    Some(id.to_string())
}

/// What to say if the login did not work the first time.
fn new_login(failure: Failure) -> Failure {
    match failure.cause {
        Cause::Unauthorized => Failure::new(
            failure.cause,
            "Discord does not accept this bot token. Copy it again from the page of the bot. Discord shows it only once, so you may have to reset it there.",
        ),
        _ => failure,
    }
}

/// There is nothing to test yet.
fn not_connected(failure: Failure) -> Failure {
    Failure::new(failure.cause, failure.message.replace(THEN_TEST, ""))
}

impl<'a> Discord<'a> {
    /// Knows nothing but the token yet.
    fn new(services: &'a Services, token: &ApiKey) -> Result<Self, Failure> {
        let token = token.trimmed();
        let login = Login {
            token: token.ok_or_else(|| Failure::refused("Enter the token of the bot."))?,
            bot_id: String::new(),
            server: String::new(),
            channel: String::new(),
        };
        Ok(Self { services, login })
    }

    pub async fn channel(&self) -> Result<Stored, Failure> {
        // Only this says that the token does not work any more, and not that the bot lost the channel.
        let me = self.me().await?;
        self.load(me.username).await.map(|(_, stored)| stored)
    }

    async fn me(&self) -> Result<Me, Failure> {
        self.get(&["users", "@me"]).await
    }

    /// The id of the server, and the channel. `bot` is the user name of the bot. Fails if the bot may not do there what
    /// Piggy needs.
    async fn load(&self, bot: String) -> Result<(String, Stored), Failure> {
        let Login {
            bot_id, channel, ..
        } = &self.login;
        let room: Room = self.get(&["channels", channel]).await?;
        let guild = room.guild_id.clone().filter(|_| room.can_be_used());
        let guild = guild.ok_or_else(|| Failure::refused(OTHER_KIND))?;
        let rights = self.rights().await?;
        let server: Server = self.get(&["guilds", &guild]).await?;
        let rooms = self.rooms(&guild).await?;
        let stored = Stored {
            // Each bot only finds its own messages.
            remote_id: format!("{PLATFORM} {channel} {bot_id}"),
            organization: None,
            channel: Channel {
                service: Service::Direct,
                platform: PLATFORM.into(),
                name: format!("{} {}", server.name, room.name_among(&rooms)),
                handle: Some(bot),
                kind: None,
                state: State::Ready,
                note: (!rights.has(ATTACH_FILES)).then(|| NO_FILES.into()),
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
        Ok((guild, stored))
    }

    /// The channels of a server that the bot can see, and their categories.
    async fn rooms(&self, server: &str) -> Result<Vec<Room>, Failure> {
        self.get(&["guilds", server, "channels"]).await
    }

    /// What the bot may do in the channel. Fails if it is not enough.
    async fn rights(&self) -> Result<Rights, Failure> {
        let Login {
            bot_id, channel, ..
        } = &self.login;
        let path = ["channels", channel, "permissions", "member", bot_id];
        let Permissions { permissions } = self.get(&path).await?;
        let rights = Rights(permissions.parse().map_err(|_| nonsense())?);
        let missing = NEEDED.iter().filter(|(right, _)| !rights.has(*right));
        let missing: Vec<&str> = missing.map(|(_, name)| *name).collect();
        if missing.is_empty() {
            return Ok(rights);
        }
        Err(no_access(format!(
            "The bot needs more permissions in this channel on Discord: {}. Allow them in the settings of the channel.",
            missing.join(", ")
        )))
    }

    /// Publishes the next post. Its images and videos go along with it.
    pub async fn create(
        &self,
        submission: &Submission,
        may_go: impl Future<Output = Result<(), Failure>>,
    ) -> Result<Created, Failure> {
        let left = submission.time_left()?;
        let index = submission.parts.len();
        let segment = submission.segments.get(index).ok_or_else(nonsense)?;
        let nonce = nonce(submission.key, &self.login.channel, index);
        let before = submission.parts.last();
        let body = message(segment, &submission.settings, &nonce, before);
        let request = self.request(Method::POST, self.messages()).await?;
        let unread = Unread::default();
        let request = if segment.media.is_empty() {
            let request = request.header(CONTENT_TYPE, "application/json");
            request.body(body.to_string())
        } else {
            let form = form(&body, &segment.media, &unread).await?;
            let size = segment.media.iter().map(|media| media.local.size).sum();
            let timeout = http::time_for(size, left, self.services.options.answer_timeout);
            request.timeout(timeout).multipart(form)
        };
        // It can take a while to open the files.
        may_go.await?;
        let answer = self.send(request).await.and_then(|answer| check(&answer));
        let message: Message = answer
            .and_then(read)
            .map_err(|failure| unread.explain(failure))?;
        // This would be the answer to something else.
        if message.channel_id != self.login.channel {
            return Err(nonsense());
        }
        let is_last = index + 1 == submission.segments.len();
        match self.is_deleted(&message.id).await {
            Ok(true) => Err(Failure::refused(DELETED)),
            // Whatever went wrong with the question says nothing about the post. If another one follows, it is an answer to
            // this one, and Discord refuses it if this one is not there.
            Err(failure) if is_last => Err(Failure::unclear(failure.message)),
            _ => Ok(Created::Out(self.part(&message)?, None)),
        }
    }

    fn part(&self, message: &Message) -> Result<Part, Failure> {
        let (_, at) = message.when()?;
        Ok(Part {
            id: message.id.clone(),
            url: Some(format!("{}/{}", self.login.link(), message.id)),
            at,
        })
    }

    /// Whether Discord does not have a message, although it said before that it published it. It says so for a nonce that
    /// it knows, too, even if somebody has deleted the message since. Only the same answer twice says that, because Discord
    /// can need a moment.
    async fn is_deleted(&self, id: &str) -> Result<bool, Failure> {
        let is_missing = async || {
            let url = self.address(&["channels", &self.login.channel, "messages", id]);
            let answer = self.fetch(url).await?;
            let refusal = serde_json::from_str::<Refusal>(&answer.body);
            let is_unknown =
                matches!(refusal, Ok(refusal) if refusal.code == Some(UNKNOWN_MESSAGE));
            if answer.status == StatusCode::NOT_FOUND && is_unknown {
                return Ok(true);
            }
            let _: Message = read(check(&answer)?)?;
            Ok(false)
        };
        let first = is_missing().await;
        if let Ok(false) = first {
            return Ok(false);
        }
        tokio::time::sleep(self.services.options.upload_retry).await;
        match (first, is_missing().await) {
            (Err(failure), Ok(true)) => Err(failure),
            (_, second) => second,
        }
    }

    /// Finds what is wrong with the login or the channel before anything is out. After that, the rest of a thread would be
    /// missing, or Piggy could not look for a post.
    pub async fn check(&self, segments: &[Segment]) -> Result<(), Failure> {
        let rights = self.rights().await?;
        let has_files = segments.iter().any(|segment| !segment.media.is_empty());
        if has_files && !rights.has(ATTACH_FILES) {
            return Err(Failure::refused(NO_FILES));
        }
        Ok(())
    }

    /// What the bot has written in the channel since shortly before an attempt.
    pub async fn posts(&self, attempt: &Attempt) -> Result<Posts, Failure> {
        // Nothing is sent before it is due.
        let time = attempt.submitted_at.max(attempt.due_at.unwrap_or(0));
        let mut posts = Vec::new();
        let mut before: Option<u64> = None;
        for _ in 0..MAX_PAGES {
            let mut url = self.messages();
            url.query_pairs_mut()
                .append_pair("limit", &PAGE.to_string());
            if let Some(before) = before {
                url.query_pairs_mut()
                    .append_pair("before", &before.to_string());
            }
            // The newest one comes first.
            let messages: Vec<Message> = self.ask(url).await?;
            let Some(oldest) = messages.last() else {
                // Without the right to read the history, Discord just says that there is nothing. Somebody can have taken
                // it away a moment ago, so it is too early to ask before the list is there.
                self.rights().await?;
                return Ok(Posts {
                    posts,
                    is_all: true,
                });
            };
            let (oldest, at) = oldest.when()?;
            for message in messages {
                let can_be_own = matches!(message.kind, PLAIN_MESSAGE | REPLY);
                if can_be_own && message.author.id == self.login.bot_id {
                    posts.push(self.posted(message, attempt, time)?);
                }
            }
            if at < time - FARTHEST {
                return Ok(Posts {
                    posts,
                    is_all: true,
                });
            }
            // A post from last week can have thousands of messages after it.
            before = Some(oldest.min(first_id_at(time + FARTHEST)));
        }
        Ok(Posts {
            posts,
            is_all: false,
        })
    }

    fn posted(&self, message: Message, attempt: &Attempt, time: i64) -> Result<Posted, Failure> {
        let part = self.part(&message)?;
        // The name of each file has its id in it, so Piggy knows the files of another post.
        let segments = attempt.content.segments.iter();
        let files: Vec<String> = segments
            .flat_map(|segment| &segment.media)
            .map(|media| media.id.to_string())
            .collect();
        let is_known = |file: &Attachment| files.iter().any(|id| file.filename.contains(id));
        Ok(Posted {
            same_time: (time - EARLY..=time + LATE).contains(&part.at),
            part,
            text: message.content,
            reply_to: message.message_reference.and_then(|to| to.message_id),
            is_own: message.attachments.iter().all(is_known),
            files: message.attachments.len(),
            warning: String::new(),
        })
    }

    async fn get<T: DeserializeOwned>(&self, path: &[&str]) -> Result<T, Failure> {
        self.ask(self.address(path)).await
    }

    async fn ask<T: DeserializeOwned>(&self, url: Url) -> Result<T, Failure> {
        read(check(&self.fetch(url).await?)?)
    }

    /// Waits for a short limit. A look can take many questions, and the next one would start with the first page again.
    async fn fetch(&self, url: Url) -> Result<http::Answer, Failure> {
        let request = self.request(Method::GET, url.clone()).await?;
        let answer = self.send(request).await?;
        if answer.status != StatusCode::TOO_MANY_REQUESTS {
            return Ok(answer);
        }
        let limit = check(&answer).err().and_then(|failure| failure.retry_at());
        let pause = limit.map(|until| (until - unix_now()).max(1));
        let Some(pause) = pause.filter(|pause| *pause <= SHORT_PAUSE) else {
            return Ok(answer);
        };
        tokio::time::sleep(Duration::from_secs(pause as u64)).await;
        self.send(self.request(Method::GET, url).await?).await
    }

    fn messages(&self) -> Url {
        self.address(&["channels", &self.login.channel, "messages"])
    }

    fn address(&self, path: &[&str]) -> Url {
        let mut url = self.services.options.discord_api.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.pop_if_empty().extend(path);
        }
        url
    }

    async fn request(&self, method: Method, url: Url) -> Result<RequestBuilder, Failure> {
        let http = &self.services.http;
        let request = http.request(method, url, "Bot ", &self.login.token).await?;
        let request = request.header(USER_AGENT, AGENT);
        Ok(request.timeout(self.services.options.answer_timeout))
    }

    async fn send(&self, request: RequestBuilder) -> Result<http::Answer, Failure> {
        http::exchange(NAME, &self.login.token, request).await
    }
}

/// Discord does not publish anything twice that the same bot sends with the same nonce within a few minutes. The key is
/// the same for all channels that a post goes to, and a bot can write into several of them. A nonce has 25 characters at
/// most: <https://docs.discord.com/developers/resources/message#create-message>.
fn nonce(key: Id, channel: &str, index: usize) -> String {
    let hash = Sha256::digest(format!("{key} {channel} {index}"));
    hash[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// What Discord gets for a post that answers the one `before`.
fn message(
    segment: &Segment,
    settings: &Map<String, Value>,
    nonce: &str,
    before: Option<&String>,
) -> Value {
    let is_set = |name| settings.get(name) == Some(&Value::Bool(true));
    let mut flags = 0;
    if is_set("disable_link_preview") {
        flags |= SUPPRESS_EMBEDS;
    }
    if is_set("disable_notification") {
        flags |= SUPPRESS_NOTIFICATIONS;
    }
    let mut body = json!({
        "content": segment.text,
        "nonce": nonce,
        "enforce_nonce": true,
        "flags": flags,
        // An AI agent can have written the text, and it must not be able to call the whole server.
        "allowed_mentions": { "parse": [] },
    });
    if let Some(before) = before {
        body["message_reference"] = json!({ "message_id": before });
    }
    if !segment.media.is_empty() {
        let files = segment.media.iter().enumerate().map(|(index, media)| {
            let mut file = json!({ "id": index, "filename": media.local.name });
            if !media.alt_text.is_empty() {
                file["description"] = json!(media.alt_text);
            }
            if is_set("has_spoiler") {
                file["is_spoiler"] = json!(true);
            }
            file
        });
        body["attachments"] = files.collect();
    }
    body
}

/// <https://docs.discord.com/developers/reference#uploading-files>
async fn form(body: &Value, files: &[Media], unread: &Unread) -> Result<multipart::Form, Failure> {
    let body = FormPart::text(body.to_string()).mime_str("application/json");
    let mut form = multipart::Form::new().part("payload_json", body.map_err(|_| nonsense())?);
    for (index, media) in files.iter().enumerate() {
        form = form.part(format!("files[{index}]"), unread.part(&media.local).await?);
    }
    Ok(form)
}

/// The first id that something can have that was made at this time.
fn first_id_at(time: i64) -> u64 {
    let milliseconds = u64::try_from(time).unwrap_or_default() * 1_000;
    milliseconds.saturating_sub(EPOCH) << 22
}

impl Message {
    /// Its id as a number, and when it was written, which is a part of that.
    fn when(&self) -> Result<(u64, i64), Failure> {
        let id: u64 = self.id.parse().map_err(|_| nonsense())?;
        Ok((id, (((id >> 22) + EPOCH) / 1_000) as i64))
    }
}

impl Room {
    fn can_be_used(&self) -> bool {
        matches!(self.kind, TEXT_CHANNEL | ANNOUNCEMENT_CHANNEL)
    }

    /// Where it is in the list of the channels, or of those with the same category.
    fn place(&self) -> (i64, u64) {
        (self.position, self.id.parse().unwrap_or_default())
    }

    fn category<'a>(&self, rooms: &'a [Self]) -> Option<&'a Self> {
        let parent = self.parent_id.as_ref()?;
        rooms.iter().find(|room| room.id == *parent)
    }

    /// What it is called. Two channels of a server can have the same name, and then it takes more to tell them apart.
    fn name_among(&self, rooms: &[Self]) -> String {
        let name = self.name.as_ref().unwrap_or(&self.id);
        let category = |room: &Self| room.category(rooms).and_then(|room| room.name.clone());
        let twins = rooms.iter().filter(|room| {
            let is_other = room.id != self.id && room.can_be_used();
            is_other && room.name == self.name
        });
        let categories: Vec<_> = twins.map(category).collect();
        if categories.is_empty() {
            return format!("#{name}");
        }
        let own = category(self).filter(|own| !categories.contains(&Some(own.clone())));
        format!("#{name} ({})", own.as_ref().unwrap_or(&self.id))
    }
}

impl Rights {
    fn has(self, right: u128) -> bool {
        self.0 & (right | ADMINISTRATOR) != 0
    }
}

/// The user can change that on Discord, and test the connection after that.
fn no_access(message: impl Display) -> Failure {
    Failure::new(Cause::Unauthorized, format!("{message}{THEN_TEST}"))
}

/// What Discord answered. Only an error that it explains itself says that it did nothing.
fn check(answer: &http::Answer) -> Result<Value, Failure> {
    let status = answer.status;
    if status.is_success() {
        return answer.json(NAME);
    }
    if status == StatusCode::PAYLOAD_TOO_LARGE {
        // Whoever says that has not even read the request, whatever else is in the answer.
        return Err(Failure::refused(
            "Discord refused this, because the files are too large.",
        ));
    }
    if let Some(trouble) = answer.trouble(NAME) {
        return Err(trouble);
    }
    let refusal: Refusal = serde_json::from_str(&answer.body).map_err(|_| nonsense())?;
    if status == StatusCode::TOO_MANY_REQUESTS
        && let Some(wait) = refusal.retry_after
    {
        let wait = (wait.ceil() as i64).clamp(1, http::LONGEST_WAIT);
        return Err(Failure::limited(NAME, unix_now() + wait));
    }
    let code = refusal.code.ok_or_else(nonsense)?;
    Err(match (status, code) {
        (StatusCode::UNAUTHORIZED, _) => Failure::unauthorized(NAME, SECRET),
        (_, UNKNOWN_CHANNEL | UNKNOWN_SERVER | MISSING_ACCESS) => no_access(NOT_VISIBLE),
        (_, MISSING_PERMISSIONS) => no_access(format!(
            "{} Allow the bot to write in the channel.",
            refusal.explain()
        )),
        _ => Failure::refused(refusal.explain()),
    })
}

impl Refusal {
    fn explain(&self) -> String {
        let mut reasons = vec![&*self.message];
        collect_reasons(&self.errors, &mut reasons);
        let reasons = reasons.iter().map(|reason| reason.trim_end_matches('.'));
        let reasons: Vec<&str> = reasons.collect();
        let reason = http::shorten(&reasons.join(". "));
        format!("Discord refused this: {reason}.")
    }
}

/// The fields of a form can have fields again: <https://docs.discord.com/developers/reference#error-messages>
fn collect_reasons<'a>(errors: &'a Value, reasons: &mut Vec<&'a str>) {
    for (name, value) in errors.as_object().into_iter().flatten() {
        if name == "_errors" {
            let list = value.as_array().into_iter().flatten();
            reasons.extend(list.filter_map(|error| error["message"].as_str()));
        } else {
            collect_reasons(value, reasons);
        }
    }
}

fn read<T: DeserializeOwned>(answer: Value) -> Result<T, Failure> {
    serde_json::from_value(answer).map_err(|_| nonsense())
}

fn nonsense() -> Failure {
    Failure::unclear("Discord gave an answer that makes no sense.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_enter_a_channel_in_many_ways() {
        for (text, channel) in [
            ("https://discord.com/channels/12/345", Some("345")),
            (" discord.com/channels/12/345/ ", Some("345")),
            ("https://discord.com/channels/12/345/678", Some("345")),
            ("https://ptb.discord.com/channels/12/345?a=b", Some("345")),
            ("https://canary.discord.com/channels/12/345#a", Some("345")),
            ("https://discordapp.com/channels/12/345", Some("345")),
            ("345", Some("345")),
            // A conversation. Discord says then that it is no channel of a server.
            ("https://discord.com/channels/@me/345", Some("345")),
            ("", None),
            ("#news", None),
            ("https://discord.com/channels/12", None),
            ("https://discord.com/channels/12/../345", None),
            ("https://discord.gg/abc", None),
            ("https://example.com/channels/12/345", None),
            ("https://notdiscord.com/channels/12/345", None),
        ] {
            assert_eq!(channel_of(text).as_deref(), channel, "{text}");
        }
    }

    #[test]
    fn every_post_has_its_own_nonce() {
        let (key, other) = (Id::new(), Id::new());
        let first = nonce(key, "345", 0);
        assert_eq!(first.len(), 24);
        assert_eq!(first, nonce(key, "345", 0));
        for another in [
            nonce(key, "345", 1),
            nonce(key, "346", 0),
            nonce(other, "345", 0),
        ] {
            assert_ne!(first, another);
        }
    }

    #[test]
    fn an_id_says_when_a_message_was_written() {
        // The example of the docs, from 2016-04-30 11:18:25.796 UTC.
        let message = Message {
            id: "175928847299117063".into(),
            kind: PLAIN_MESSAGE,
            channel_id: String::new(),
            author: Author { id: String::new() },
            content: String::new(),
            attachments: Vec::new(),
            message_reference: None,
        };
        let (id, at) = message.when().unwrap();
        assert_eq!(at, 1_462_015_105);
        assert!(first_id_at(at) <= id && id < first_id_at(at + 1));
        assert_eq!(first_id_at(0), 0);
    }
}
