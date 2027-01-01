//! Mastodon: <https://docs.joinmastodon.org/client/intro/>. Everybody can run a server, so each one has its own
//! address, version and limits.

use std::time::{Duration, Instant};

use piggy_rules::Service;
use reqwest::{
    Method, RequestBuilder, StatusCode,
    header::CONTENT_TYPE,
    multipart::{self, Part as FormPart},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use url::Url;

use super::{DAY, EARLY, LATE, Part, Posted, Posts, make_sure};
use crate::{
    channel::{Channel, Reminders, State, Stored},
    config,
    delivery::Attempt,
    services::{ApiKey, Cause, Failure, File, RemoteFile, Services, Submission, html, http},
    time::{from_iso, unix_now},
};

/// In the catalog.
pub const PLATFORM: &str = "mastodon";
const NAME: &str = "Mastodon";
/// How many posts a server lists at once.
const PAGE: usize = 40;
/// How many times Piggy asks for older posts before it leaves the question to the user.
const MAX_PAGES: usize = 10;
/// A video can take minutes.
const LONGEST_PROCESSING: Duration = Duration::from_secs(10 * 60);
/// How often to ask about the same file again after a lost answer.
const POLL_RETRIES: u32 = 2;

/// What the access token has to allow, and the wider scopes that include it.
/// <https://docs.joinmastodon.org/api/oauth-scopes/>
const SCOPES: [&[&str]; 4] = [
    &["profile", "read:accounts", "read"],
    &["read:statuses", "read"],
    &["write:statuses", "write"],
    &["write:media", "write"],
];

/// A server answers as if it had published a post with something that its administrators see as spam.
/// <https://github.com/mastodon/mastodon/blob/v5.0.4/app/lib/antispam.rb>
const DROPPED: &str = "Mastodon did not publish this, because your server takes something in it for spam. Change it before you publish it again.";

/// What a server that still knows the key says is that the post is not there.
/// <https://github.com/mastodon/mastodon/blob/v5.0.4/app/services/post_status_service.rb>
const DELETED: &str = "Mastodon published this before, and the post was deleted there since. Change it, or publish it again in an hour.";

#[derive(Deserialize)]
pub struct Form {
    server: String,
    token: ApiKey,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Login {
    /// Without a path.
    pub server: Url,
    /// The id of the account there.
    account: String,
    #[serde(serialize_with = "ApiKey::store")]
    token: ApiKey,
}

pub struct Mastodon<'a> {
    pub services: &'a Services,
    pub login: Login,
}

#[derive(Deserialize)]
struct Instance {
    domain: String,
    configuration: Configuration,
}

#[derive(Deserialize)]
struct Configuration {
    statuses: StatusLimits,
}

#[derive(Deserialize)]
struct StatusLimits {
    max_characters: u32,
}

/// What the access token belongs to.
#[derive(Deserialize)]
struct Application {
    name: String,
    /// Since version 4.3.
    scopes: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Me {
    id: String,
    username: String,
    #[serde(default)]
    display_name: String,
}

#[derive(Deserialize)]
struct Uploaded {
    id: String,
}

#[derive(Deserialize)]
struct Status {
    id: String,
    url: Option<String>,
    created_at: String,
    in_reply_to_id: Option<String>,
    /// HTML.
    #[serde(default)]
    content: String,
    #[serde(default)]
    spoiler_text: String,
    #[serde(default)]
    media_attachments: Vec<Value>,
    /// What it was written with. Only the author sees it.
    application: Option<Application>,
}

#[derive(Deserialize)]
struct Source {
    text: String,
}

/// The login that the user entered, if it works, and the channel of the account.
pub async fn connect(services: &Services, form: Form) -> Result<(Login, Stored), Failure> {
    let server = http::parse_address(server_in(&form.server)).filter(config::is_secure);
    let server = server.ok_or_else(|| {
        Failure::refused(
            "Enter the address of your Mastodon server. It starts with https://, such as https://mastodon.social.",
        )
    })?;
    let token = form.token.trimmed();
    let token = token.ok_or_else(|| Failure::refused("Enter the access token."))?;
    let login = Login {
        server: server.join("/").map_err(|_| nonsense())?,
        account: String::new(),
        token,
    };
    let mut mastodon = Mastodon { services, login };
    let loaded = mastodon.load().await;
    let (account, stored) = loaded.map_err(|failure| match failure.cause {
        Cause::Unauthorized => Failure::new(
            failure.cause,
            "Mastodon does not accept this access token. Copy it again from the application in Mastodon.",
        ),
        _ => failure,
    })?;
    mastodon.login.account = account;
    Ok((mastodon.login, stored))
}

/// People know their server from their handle, such as "@acme@mastodon.social", so they can enter that. In the address of a
/// profile, the handle comes after a slash.
fn server_in(address: &str) -> &str {
    match address.rsplit_once('@') {
        Some((name, server)) if !name.contains('/') => server,
        _ => address,
    }
}

impl Mastodon<'_> {
    pub async fn channel(&self) -> Result<Stored, Failure> {
        self.load().await.map(|(_, stored)| stored)
    }

    /// The id of the account, and its channel.
    async fn load(&self) -> Result<(String, Stored), Failure> {
        let instance = self.instance().await?;
        self.check_scopes().await?;
        let me: Me = self
            .get(&["api", "v1", "accounts", "verify_credentials"])
            .await?;
        let server = self.login.server.origin().ascii_serialization();
        let name = me.display_name.trim();
        let stored = Stored {
            remote_id: format!("{PLATFORM} {server} {}", me.id),
            organization: None,
            channel: Channel {
                service: Service::Direct,
                platform: PLATFORM.into(),
                name: if name.is_empty() { &me.username } else { name }.to_owned(),
                handle: Some(format!("{}@{}", me.username, instance.domain)),
                kind: None,
                state: State::Ready,
                note: None,
                text_limit: Some(instance.configuration.statuses.max_characters),
                reminders: Reminders::Never,
                default_reminder: false,
                slots: None,
                boards: None,
                schema: None,
                tools: Vec::new(),
                defaults: Map::new(),
            },
        };
        Ok((me.id, stored))
    }

    async fn instance(&self) -> Result<Instance, Failure> {
        let url = self.address(&["api", "v2", "instance"]);
        let answer = self.send(self.request(Method::GET, url).await?).await?;
        serde_json::from_str(&answer.body)
            .map_err(|_| Failure::refused("There is no Mastodon at this address."))
    }

    async fn application(&self) -> Result<Application, Failure> {
        self.get(&["api", "v1", "apps", "verify_credentials"]).await
    }

    /// Otherwise the first post would show what the access token does not allow, or worse, the first one that
    /// Piggy has to look for.
    async fn check_scopes(&self) -> Result<(), Failure> {
        let Some(scopes) = self.application().await?.scopes else {
            return Ok(());
        };
        let is_missing = |fine: &&&[&str]| {
            let mut fine = fine.iter();
            !fine.any(|scope| scopes.iter().any(|has| has == scope))
        };
        let missing: Vec<&str> = SCOPES
            .iter()
            .filter(is_missing)
            .map(|fine| fine[0])
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(Failure::refused(format!(
            "The access token does not allow everything that Piggy needs. Change the application in Mastodon so that it has {} too, and copy its new access token.",
            missing.join(", ")
        )))
    }

    /// Uploads a file for one post: Mastodon does not let another post have it.
    pub async fn upload(&self, file: &File) -> Result<RemoteFile, Failure> {
        let body = http::read(file, 0, file.size).await?;
        let part = FormPart::stream_with_length(body, file.size).file_name(file.name.clone());
        let part = part.mime_str(&file.mime).map_err(|_| nonsense())?;
        let mut form = multipart::Form::new().part("file", part);
        if !file.alt_text.is_empty() {
            form = form.text("description", file.alt_text.clone());
        }
        let url = self.address(&["api", "v2", "media"]);
        let timeout = self.services.options.answer_timeout + http::upload_time(file.size);
        let request = self.request(Method::POST, url).await?;
        let answer = self.send(request.timeout(timeout).multipart(form)).await?;
        let Uploaded { id } = read(check(&answer)?)?;
        if answer.status == StatusCode::ACCEPTED {
            self.wait_for(&id).await?;
        }
        Ok(RemoteFile {
            id,
            ..RemoteFile::default()
        })
    }

    /// A post cannot have a file that the server is still converting.
    async fn wait_for(&self, file: &str) -> Result<(), Failure> {
        let start = Instant::now();
        let mut failures = 0;
        while start.elapsed() < LONGEST_PROCESSING {
            tokio::time::sleep(self.services.options.upload_retry).await;
            match self.ready(file).await {
                Ok(true) => return Ok(()),
                Ok(false) => failures = 0,
                Err(failure) => {
                    // Trying the whole post again would upload all its files again.
                    let lost = matches!(failure.cause, Cause::Unreachable | Cause::Unclear);
                    failures += 1;
                    if !lost || failures > POLL_RETRIES {
                        return Err(failure);
                    }
                }
            }
        }
        Err(Failure::refused(
            "Mastodon takes too long to convert a video of this post.",
        ))
    }

    async fn ready(&self, file: &str) -> Result<bool, Failure> {
        let url = self.address(&["api", "v1", "media", file]);
        let answer = self.send(self.request(Method::GET, url).await?).await?;
        match answer.status {
            StatusCode::OK => {
                let Uploaded { id } = read(check(&answer)?)?;
                (id == file).then_some(true).ok_or_else(nonsense)
            }
            StatusCode::PARTIAL_CONTENT => Ok(false),
            _ => {
                check(&answer)?;
                Err(nonsense())
            }
        }
    }

    pub async fn create(&self, submission: &Submission) -> Result<Part, Failure> {
        let index = submission.parts.len();
        let segment = submission.segments.get(index).ok_or_else(nonsense)?;
        let files: Vec<&str> = segment.media.iter().map(|file| &*file.file.id).collect();
        let mut body = json!({ "status": segment.text, "media_ids": files });
        if let Some(before) = submission.parts.last() {
            body["in_reply_to_id"] = json!(before);
        }
        for name in ["visibility", "spoiler_text", "sensitive"] {
            if let Some(value) = submission.settings.get(name) {
                body[name] = value.clone();
            }
        }
        if body["visibility"] == "followers_only" {
            body["visibility"] = json!("private");
        }
        let url = self.address(&["api", "v1", "statuses"]);
        let request = self.request(Method::POST, url).await?;
        let request = request
            .header(CONTENT_TYPE, "application/json")
            // For an hour, Mastodon does not publish anything again that comes with the same key.
            .header("Idempotency-Key", format!("{}-{index}", submission.key))
            .body(body.to_string());
        let answer = self.send(request).await?;
        if answer.status == StatusCode::NOT_FOUND {
            return Err(Failure::refused(match index {
                0 => DELETED,
                _ => "The post before it is not on Mastodon any more.",
            }));
        }
        let status: Status = read(check(&answer)?)?;
        let is_dropped = [self.is_dropped(&status.id), self.is_dropped(&status.id)];
        make_sure(self.services, submission, DROPPED, is_dropped).await?;
        Ok(status.into_part())
    }

    /// Whether the server does not have a post, although it said before that it is online.
    async fn is_dropped(&self, id: &str) -> Result<bool, Failure> {
        let url = self.address(&["api", "v1", "statuses", id]);
        let answer = self.send(self.request(Method::GET, url).await?).await?;
        if answer.status == StatusCode::NOT_FOUND {
            return Ok(true);
        }
        check(&answer).map(|_| false)
    }

    /// Costs two requests, one more for each post that came at the same time, and one more for every 40 posts since.
    pub async fn posts(&self, attempt: &Attempt) -> Result<Posts, Failure> {
        // Nothing is sent before it is due.
        let time = attempt.submitted_at.max(attempt.due_at.unwrap_or(0));
        // The user can give it another name.
        let own = self.application().await?.name;
        let (statuses, is_all) = self.statuses(time - EARLY).await?;
        let mut posts = Vec::new();
        for status in statuses {
            let at = status.time();
            let is_own = status
                .application
                .as_ref()
                .is_none_or(|app| app.name == own);
            if at < time - DAY {
                continue;
            }
            let same_time = (time - EARLY..=time + LATE).contains(&at);
            let text = if same_time {
                self.text(&status.id).await?
            } else {
                Some(html::to_text(&status.content))
            };
            // It can be deleted by now.
            let Some(text) = text else { continue };
            posts.push(Posted {
                title: String::new(),
                text,
                same_markup: true,
                reply_to: status.in_reply_to_id.clone(),
                same_time,
                is_own,
                files: status.media_attachments.len(),
                warning: status.spoiler_text.clone(),
                part: status.into_part(),
            });
        }
        Ok(Posts { posts, is_all })
    }

    /// The posts of the account, and whether these are all that came after `start`.
    async fn statuses(&self, start: i64) -> Result<(Vec<Status>, bool), Failure> {
        let account = &self.login.account;
        let mut statuses: Vec<Status> = Vec::new();
        for _ in 0..MAX_PAGES {
            let mut url = self.address(&["api", "v1", "accounts", account, "statuses"]);
            url.query_pairs_mut()
                .append_pair("limit", &PAGE.to_string())
                .append_pair("exclude_reblogs", "true");
            if let Some(oldest) = statuses.last() {
                url.query_pairs_mut().append_pair("max_id", &oldest.id);
            }
            let answer = self.send(self.request(Method::GET, url).await?).await?;
            let page: Vec<Status> = read(check(&answer)?)?;
            // The newest one comes first.
            let is_last =
                page.len() < PAGE || page.last().is_some_and(|oldest| oldest.time() < start);
            statuses.extend(page);
            if is_last {
                return Ok((statuses, true));
            }
        }
        Ok((statuses, false))
    }

    /// What was written, without what Mastodon made of it. `None` if the post is gone.
    async fn text(&self, id: &str) -> Result<Option<String>, Failure> {
        let url = self.address(&["api", "v1", "statuses", id, "source"]);
        let answer = self.send(self.request(Method::GET, url).await?).await?;
        if answer.status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let Source { text } = read(check(&answer)?)?;
        Ok(Some(text))
    }

    async fn get<T: DeserializeOwned>(&self, path: &[&str]) -> Result<T, Failure> {
        let request = self.request(Method::GET, self.address(path)).await?;
        read(check(&self.send(request).await?)?)
    }

    fn address(&self, path: &[&str]) -> Url {
        let mut url = self.login.server.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.pop_if_empty().extend(path);
        }
        url
    }

    async fn request(&self, method: Method, url: Url) -> Result<RequestBuilder, Failure> {
        let http = &self.services.http;
        let request = http.request(method, url, "Bearer ", &self.login.token);
        Ok(request.await?.timeout(self.services.options.answer_timeout))
    }

    async fn send(&self, request: RequestBuilder) -> Result<http::Answer, Failure> {
        http::send(NAME, "access token", &[&self.login.token], request).await
    }
}

impl Status {
    fn time(&self) -> i64 {
        from_iso(&self.created_at).unwrap_or_else(unix_now)
    }

    fn into_part(self) -> Part {
        Part {
            at: self.time(),
            id: self.id,
            url: self.url,
        }
    }
}

fn check(answer: &http::Answer) -> Result<Value, Failure> {
    if answer.status.is_success() {
        return answer.json(NAME);
    }
    Err(Failure::refused(match answer.reason() {
        Some(reason) => format!("Mastodon refused this: {reason}"),
        None => format!("Mastodon refused this ({}).", answer.status),
    }))
}

fn read<T: DeserializeOwned>(answer: Value) -> Result<T, Failure> {
    serde_json::from_value(answer).map_err(|_| nonsense())
}

fn nonsense() -> Failure {
    Failure::unclear("Mastodon gave an answer that makes no sense.")
}
