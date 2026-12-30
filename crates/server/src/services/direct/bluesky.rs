//! Bluesky: <https://atproto.com/specs/xrpc>. A post is a record in the repository of its author. That is on the server
//! of the account ("PDS"), which anybody can run, and which an account can leave for another one.

mod record;

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::body::Bytes;
use piggy_rules::{
    Service,
    bluesky::{Target, rich_text},
};
use reqwest::{Method, RequestBuilder, StatusCode, header::CONTENT_TYPE};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use url::{Host, Url};

use super::Part;
use crate::{
    account,
    auth::lock,
    channel::{self, Channel, Reminders, State, Stored},
    config,
    delivery::Content,
    id::Id,
    services::{
        ApiKey, Cause, Failure, File, Look, Media, RemoteFile, Segment, Services, Submission, http,
        photo::{self, Photo, Problem},
        video::{self, Video},
    },
    time::{from_iso, to_iso_ms, unix_now, unix_now_ms},
};

/// In the catalog.
pub const PLATFORM: &str = "bluesky";
pub const NAME: &str = "Bluesky";
const SECRET: &str = "app password";
const POST: &str = "app.bsky.feed.post";
const REPLIES: &str = "app.bsky.feed.threadgate";
/// A post cannot have more images in the way that every app knows.
const FEW_IMAGES: usize = 4;
/// The most that Bluesky takes for an image, in bytes. Piggy makes larger ones smaller.
const MAX_IMAGE: usize = 2_000_000;
/// A video can take minutes.
const LONGEST_PROCESSING: Duration = Duration::from_secs(10 * 60);
/// How long the video service may put a video into the repository. It gets the video first, which can take a while.
/// Bluesky allows an hour at most, and the clocks may differ.
const VIDEO_ACCESS: Duration = Duration::from_secs(50 * 60);
/// A slower upload would be for nothing.
const LONGEST_UPLOAD: Duration = VIDEO_ACCESS.saturating_sub(LONGEST_PROCESSING);
/// How long to wait before the next login if a server did not answer the last one, in seconds. It counts them, and takes
/// only some of them a day.
const LOGIN_PAUSE: i64 = 5 * 60;

const NO_HANDLE: &str = "Enter your handle on Bluesky, such as name.bsky.social. Your email address does not work here.";
/// What a server says if it cannot confirm the handle, for example because the domain of it is gone for a while.
const NO_NAME: &str = "handle.invalid";
/// Whoever has the password of the account can do everything with it.
const NO_APP_PASSWORD: &str = "This is not an app password. Create one in the settings of Bluesky, and never enter the password of your account here. An app password looks like abcd-efgh-ijkl-mnop.";
const BROKEN_IMAGE: &str = "Piggy cannot read an image of this post, so it cannot take out what the image says about you, such as a place. Save the image again as a JPEG or PNG file, and replace it.";
const LARGE_IMAGE: &str = "An image of this post has too many pixels for Piggy to get it ready for Bluesky. Save it with fewer pixels, and replace it.";
const LARGE_ANIMATION: &str = "An animated image of this post is too large. Bluesky takes up to 2 MB, and Piggy would make a still picture of it. Make it smaller yourself, and replace it.";
const NO_VIDEOS: &str = "Bluesky does not take a video from this account. Confirm the email address of the account in the settings of Bluesky, and try again.";

#[derive(Deserialize)]
pub struct Form {
    handle: String,
    password: ApiKey,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Login {
    /// Without a path.
    server: Url,
    /// The DID, which an account keeps for good.
    account: String,
    /// It can change.
    pub handle: String,
    #[serde(serialize_with = "ApiKey::store")]
    password: ApiKey,
    session: Session,
}

/// Logging in is only allowed a few times a day, so Piggy keeps this.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Session {
    /// Works for some hours.
    #[serde(alias = "accessJwt", serialize_with = "ApiKey::store")]
    access: ApiKey,
    /// Gets the next session, once.
    #[serde(alias = "refreshJwt", serialize_with = "ApiKey::store")]
    refresh: ApiKey,
}

/// Piggy renews the session, and the account can move. The user did not enter another login then.
impl PartialEq for Login {
    fn eq(&self, other: &Self) -> bool {
        self.account == other.account && self.password == other.password
    }
}

impl Login {
    /// The server knows all of them, and could repeat them in any answer.
    fn secrets(&self) -> [&ApiKey; 3] {
        [&self.password, &self.session.access, &self.session.refresh]
    }
}

pub struct Bluesky<'a> {
    services: &'a Services,
    /// With the latest session.
    login: Mutex<Login>,
    /// The user is just entering it. The database can still have the one that it replaces.
    is_new: bool,
    /// The accounts of the handles in the post, if they have one. See [`Bluesky::prepare`].
    mentioned: Mutex<HashMap<String, Option<String>>>,
}

/// What a DID stands for: <https://atproto.com/specs/did>
#[derive(Deserialize)]
struct Document {
    #[serde(default)]
    service: Vec<DocumentService>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocumentService {
    id: String,
    /// Something else than text for other services.
    service_endpoint: Value,
}

#[derive(Deserialize)]
struct Resolved {
    did: String,
}

#[derive(Deserialize)]
struct Me {
    /// Or [`NO_NAME`].
    handle: String,
    active: Option<bool>,
    /// Why it is not active.
    status: Option<String>,
}

#[derive(Deserialize)]
struct Uploaded {
    /// It goes into the post as it is.
    blob: Value,
}

#[derive(Deserialize)]
struct VideoAccess {
    token: ApiKey,
}

/// The login that the user entered, if it works, and the channel of the account.
pub async fn connect(services: &Services, form: Form) -> Result<(Login, Stored), Failure> {
    let handle = read_handle(&form.handle).ok_or_else(|| Failure::refused(NO_HANDLE))?;
    let password = form.password.trimmed().filter(is_app_password);
    let password = password.ok_or_else(|| Failure::refused(NO_APP_PASSWORD))?;
    let account = resolve(services, &handle).await?.ok_or_else(|| {
        Failure::refused(format!(
            "There is no account with the handle {handle} on Bluesky."
        ))
    })?;
    let login = log_in(services, &account, &handle, password).await;
    let login = login.map_err(|failure| match failure.cause {
        Cause::Unauthorized => Failure::new(
            failure.cause,
            format!("Bluesky does not accept this app password for {handle}. Create a new one there, and copy it."),
        ),
        _ => failure,
    })?;
    let bluesky = Bluesky {
        is_new: true,
        ..Bluesky::new(services, login)
    };
    let stored = bluesky.channel().await?;
    Ok((bluesky.login(), stored))
}

/// The handle in what a person wrote or copied, which can be the address of the profile.
fn read_handle(text: &str) -> Option<String> {
    // The app puts invisible characters around a handle.
    let is_visible = |c: &char| !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    let text: String = text.chars().filter(is_visible).collect();
    let text = text.trim();
    let handle = match text.split_once("/profile/") {
        Some((_, rest)) => rest.split(['/', '?', '#']).next()?,
        None => text.trim_start_matches('@'),
    };
    let is_label = |label: &str| {
        let is_letter = |c: char| c.is_ascii_alphanumeric() || c == '-';
        !label.is_empty() && label.chars().all(is_letter)
    };
    let is_handle = handle.contains('.') && handle.split('.').all(is_label);
    is_handle.then(|| handle.to_ascii_lowercase())
}

fn is_app_password(password: &ApiKey) -> bool {
    let parts: Vec<&str> = password.0.split('-').collect();
    let is_part = |part: &&str| part.len() == 4 && part.chars().all(|c| c.is_ascii_alphanumeric());
    parts.len() == 4 && parts.iter().all(is_part)
}

/// The DID of the account with this handle. `None` if there is none.
async fn resolve(services: &Services, handle: &str) -> Result<Option<String>, Failure> {
    let method = "com.atproto.identity.resolveHandle";
    let url = address(&services.options.bluesky_api, method, &[("handle", handle)]);
    let answer = ask(services, &[], url).await?;
    if answer.status == StatusCode::BAD_REQUEST {
        return Ok(None);
    }
    let Resolved { did } = read(check(&answer)?)?;
    Ok(Some(did))
}

/// Finds the server of an account.
async fn find_home(services: &Services, account: &str) -> Result<Url, Failure> {
    let directory = &services.options.bluesky_directory;
    let lost = || Failure::refused("Bluesky does not say on which server this account is.");
    let url = document_address(directory, account).ok_or_else(lost)?;
    let answer = ask(services, &[], url).await?;
    if !answer.status.is_success() {
        return Err(lost());
    }
    let document: Document = read(answer.json(NAME)?)?;
    let mut servers = document.service.iter();
    let server = servers.find(|service| service.id.ends_with("#atproto_pds"));
    let server = server.and_then(|server| server.service_endpoint.as_str());
    let server = server.and_then(|server| server_at(server, directory));
    server.ok_or_else(lost)
}

/// The server of an account. Its address comes from the document, where anybody can write anything, and the app password
/// goes there.
fn server_at(address: &str, directory: &Url) -> Option<Url> {
    let server = http::parse_address(address)?;
    let is_allowed = match directory.scheme() {
        // For tests, where everything is on this computer.
        "http" => config::is_secure(&server),
        _ => server.scheme() == "https" && matches!(server.host(), Some(Host::Domain(_))),
    };
    server.join("/").ok().filter(|_| is_allowed)
}

/// Where the document of a DID is. There are two kinds: <https://atproto.com/specs/did#blessed-did-methods>
fn document_address(directory: &Url, account: &str) -> Option<Url> {
    let (kind, name) = account.strip_prefix("did:")?.split_once(':')?;
    let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    if name.is_empty() || !name.chars().all(is_plain) {
        return None;
    }
    match kind {
        "plc" => {
            let mut url = directory.clone();
            url.set_path(&format!("/{account}"));
            Some(url)
        }
        "web" => Url::parse(&format!("https://{name}/.well-known/did.json")).ok(),
        _ => None,
    }
}

/// Exchanges the app password for a session.
async fn log_in(
    services: &Services,
    account: &str,
    handle: &str,
    password: ApiKey,
) -> Result<Login, Failure> {
    let server = find_home(services, account).await?;
    let url = address(&server, "com.atproto.server.createSession", &[]);
    // The server may not know the handle yet, or not any more.
    let body = json!({ "identifier": account, "password": password.0 });
    let request = services.http.without_key(Method::POST, url).await?;
    let request = request
        .timeout(services.options.answer_timeout)
        .header(CONTENT_TYPE, "application/json")
        .body(body.to_string());
    let answer = http::send(NAME, SECRET, &[&password], request).await;
    let session = answer.and_then(|answer| read(check(&answer)?));
    let session = session.map_err(|failure| match failure.cause {
        Cause::Unclear => {
            let until = unix_now() + LOGIN_PAUSE;
            Failure::new(Cause::Limited { until }, failure.message)
        }
        _ => failure,
    });
    Ok(Login {
        session: session?,
        server,
        account: account.to_owned(),
        handle: handle.to_owned(),
        password,
    })
}

impl<'a> Bluesky<'a> {
    pub fn new(services: &'a Services, login: Login) -> Self {
        Self {
            services,
            login: Mutex::new(login),
            is_new: false,
            mentioned: Mutex::default(),
        }
    }

    fn login(&self) -> Login {
        lock(&self.login).clone()
    }

    pub async fn channel(&self) -> Result<Stored, Failure> {
        let me = self.me().await?;
        let handle = Some(me.handle).filter(|handle| handle != NO_NAME);
        let handle = handle.unwrap_or_else(|| self.login().handle);
        if handle != self.login().handle {
            self.change(|login| login.handle.clone_from(&handle)).await;
        }
        let profile = self.record("app.bsky.actor.profile", "self").await?;
        let name = profile.as_ref().and_then(|one| one["displayName"].as_str());
        let name = name.map(str::trim).filter(|name| !name.is_empty());
        Ok(Stored {
            remote_id: remote_id(&self.login().account),
            organization: None,
            channel: Channel {
                service: Service::Direct,
                platform: PLATFORM.into(),
                name: name.unwrap_or(&handle).to_owned(),
                handle: Some(handle),
                kind: None,
                state: State::Ready,
                note: None,
                text_limit: None,
                reminders: Reminders::Never,
                default_reminder: false,
                slots: None,
                boards: None,
                schema: None,
                tools: Vec::new(),
                defaults: Map::new(),
            },
        })
    }

    async fn me(&self) -> Result<Me, Failure> {
        let ask = async || -> Result<Me, Failure> {
            let answer = self.get("com.atproto.server.getSession", &[]).await?;
            read(check(&answer)?)
        };
        let mut me = ask().await;
        // An account can still be on a server that it has left, or that one does not know it any more.
        let is_gone = match &me {
            Ok(me) => me.active == Some(false),
            Err(failure) => failure.cause == Cause::Refused,
        };
        if is_gone && self.has_moved().await {
            me = ask().await;
        }
        let me = me?;
        if me.active == Some(false) {
            let status = me.status.as_deref().unwrap_or("no reason given");
            return Err(Failure::refused(format!(
                "This account is not active on Bluesky ({status}), so nothing can be published on it."
            )));
        }
        Ok(me)
    }

    /// Uploads a file for one post. Bluesky deletes it if none has it soon.
    pub async fn upload(&self, file: &File) -> Result<RemoteFile, Failure> {
        // This renews an access token that is over. A server can hang up on a large file that comes with one.
        self.me().await?;
        let embed = if file.mime.starts_with("video/") {
            self.upload_video(file).await?
        } else {
            self.upload_image(file).await?
        };
        Ok(RemoteFile {
            embed,
            ..RemoteFile::default()
        })
    }

    async fn upload_image(&self, file: &File) -> Result<Value, Failure> {
        let photo = self.photo(file).await?;
        let body = Some((photo.mime, photo.bytes.into()));
        let method = "com.atproto.repo.uploadBlob";
        let answer = self.call(Method::POST, method, &[], body).await?;
        let Uploaded { blob } = read(check(&answer)?)?;
        let size = json!({ "width": photo.width, "height": photo.height });
        Ok(json!({ "image": blob, "aspectRatio": size }))
    }

    /// Bluesky does not look at how the camera was held, and does not make an image smaller by itself.
    async fn photo(&self, file: &File) -> Result<Photo, Failure> {
        let drawing = self.services.drawing.clone().lock_owned().await;
        let (path, mime) = (file.path.clone(), file.mime.clone());
        let photo = tokio::task::spawn_blocking(move || {
            // This goes on if nobody waits for it any more. The guides say how much memory Piggy needs, and that is for
            // one image.
            let _drawing = drawing;
            let bytes = std::fs::read(path)?;
            std::io::Result::Ok(photo::prepare(&mime, bytes, MAX_IMAGE))
        });
        let photo = photo.await.map_err(std::io::Error::other).flatten();
        let photo = photo.map_err(|error| http::unreadable(file, &error))?;
        photo.map_err(|problem| {
            Failure::refused(match problem {
                Problem::Unreadable => BROKEN_IMAGE,
                Problem::Animated => LARGE_ANIMATION,
                Problem::TooLarge => LARGE_IMAGE,
            })
        })
    }

    /// The video service converts the video, and puts it into the repository of the account:
    /// <https://bsky.network/docs/about-bluesky-content/video>
    async fn upload_video(&self, file: &File) -> Result<Value, Failure> {
        let Login {
            server, account, ..
        } = self.login();
        let host = server.host_str().unwrap_or_default();
        let port = server.port().map(|port| format!("%3A{port}"));
        let access = [
            (
                "aud",
                &*format!("did:web:{host}{}", port.unwrap_or_default()),
            ),
            ("lxm", "com.atproto.repo.uploadBlob"),
            (
                "exp",
                &(unix_now() + VIDEO_ACCESS.as_secs() as i64).to_string(),
            ),
        ];
        let answer = self.get("com.atproto.server.getServiceAuth", &access);
        let VideoAccess { token } = read(check(&answer.await?)?)?;
        let videos = &self.services.options.bluesky_video;
        let query = [("did", &*account), ("name", &file.name)];
        let url = address(videos, "app.bsky.video.uploadVideo", &query);
        let http = &self.services.http;
        let answer_timeout = self.services.options.answer_timeout;
        let request = http.request(Method::POST, url, "Bearer ", &token).await?;
        let request = request
            .timeout(http::time_for(file.size, LONGEST_UPLOAD, answer_timeout))
            .header(CONTENT_TYPE, &file.mime);
        let Video { size, notes } = read_video(file).await?;
        let hide = move |at, part: &mut [u8]| video::hide(&notes, at, part);
        let request = http::with_changed_file(request, file, hide).await?;
        let answer = http::send(NAME, SECRET, &[&token], request).await;
        let answer = answer.map_err(|failure| match failure.cause {
            // This says nothing about the app password.
            Cause::Unauthorized => Failure::refused(NO_VIDEOS),
            _ => failure,
        });
        let job = match video_job(&answer?)? {
            Job::Done(blob) => return Ok(shaped(&blob, size)),
            Job::Running(job) => job,
        };
        let start = Instant::now();
        while start.elapsed() < LONGEST_PROCESSING {
            tokio::time::sleep(self.services.options.upload_retry).await;
            let url = address(videos, "app.bsky.video.getJobStatus", &[("jobId", &job)]);
            match ask(self.services, &[&token], url).await {
                Ok(answer) => {
                    if let Job::Done(blob) = video_job(&answer)? {
                        return Ok(shaped(&blob, size));
                    }
                }
                // Another upload would take longer than another question.
                Err(failure) if failure.cause != Cause::Refused => {}
                Err(failure) => return Err(failure),
            }
        }
        Err(Failure::refused(
            "Bluesky takes too long to convert a video of this post.",
        ))
    }

    /// Finds the accounts that the post mentions. Then it makes sure that the session works, and that the account is
    /// still on that server, so that [`Bluesky::create`] does not have to wait for another session.
    pub async fn prepare(&self, segments: &[Segment]) -> Result<(), Failure> {
        for segment in segments {
            for facet in rich_text(segment.text.trim()).facets {
                if let Target::Mention(handle) = facet.target
                    && !lock(&self.mentioned).contains_key(&handle)
                {
                    let account = resolve(self.services, &handle).await?;
                    lock(&self.mentioned).insert(handle, account);
                }
            }
        }
        self.me().await?;
        Ok(())
    }

    /// Publishes a whole thread at once. Either all of its posts are there after that, or nothing has changed.
    pub async fn create(
        &self,
        submission: &Submission,
        may_go: impl Future<Output = Result<(), Failure>>,
    ) -> Result<Vec<Part>, Failure> {
        let keys = record::keys(submission.post, submission.segments.len());
        let has_rule = self.has_rule(&keys).await?;
        let now = unix_now_ms();
        let writes = self.writes(submission, &keys, now, has_rule)?;
        let account = self.login().account;
        let body = json!({ "repo": account, "validate": true, "writes": writes });
        let body = Some(("application/json", body.to_string().into()));
        let method = "com.atproto.repo.applyWrites";
        may_go.await?;
        // Nothing here waits for another session, because the user can remove the account in the meantime.
        let answer = self.send(&Method::POST, method, &[], body.as_ref()).await;
        if is_over(&answer) {
            let message = "Bluesky has just ended the session of this account.";
            return Err(Failure::new(Cause::Unreachable, message));
        }
        let failure = match answer {
            Ok(answer) if answer.status.is_success() => {
                if self.has_all(&answer, &writes) {
                    return Ok(self.parts(&keys, now / 1000));
                }
                nonsense()
            }
            // Something between Piggy and the server can also say no, and then nobody knows.
            Ok(answer) if error_name(&answer).is_none() => nonsense(),
            Ok(answer) => return Err(refused(&answer)),
            Err(failure) if failure.cause == Cause::Unclear => failure,
            Err(failure) => return Err(failure),
        };
        // The same answer comes if an earlier attempt with these keys arrived.
        match self.first(&keys).await {
            Ok(Some(first)) if first.is(submission.version) => Ok(self.parts(&keys, first.at())),
            // Piggy may still know that one, and finds out when it looks again.
            Ok(Some(first)) => Err(Failure {
                other: Some(first.url),
                ..failure
            }),
            _ => Err(failure),
        }
    }

    /// Whether there is a choice of who can reply already. The app of Bluesky deletes a post without it, so it can be from
    /// another version, and would count for this one too.
    async fn has_rule(&self, keys: &[String]) -> Result<bool, Failure> {
        let first = keys.first().ok_or_else(nonsense)?;
        let rule = self.record(REPLIES, first).await;
        rule.map(|rule| rule.is_some())
            .map_err(|failure| match failure.cause {
                // Nothing was sent yet.
                Cause::Unclear => Failure::new(Cause::Unreachable, failure.message),
                _ => failure,
            })
    }

    /// Whether the server says that it has written exactly this.
    fn has_all(&self, answer: &http::Answer, writes: &[Value]) -> bool {
        let account = self.login().account;
        let answer = answer.json(NAME).unwrap_or_default();
        let name = |write: &Value| {
            let (collection, key) = (write["collection"].as_str()?, write["rkey"].as_str()?);
            Some(uri(&account, collection, key))
        };
        let is_one = |(result, write): (&Value, &Value)| {
            let written = result["uri"].as_str();
            // What is deleted has no address.
            write["value"].is_null() || (written.is_some() && written == name(write).as_deref())
        };
        answer["results"].as_array().is_some_and(|results| {
            results.len() == writes.len() && results.iter().zip(writes).all(is_one)
        })
    }

    /// The posts, and who can reply to them. `has_rule` if the server knows that from another version.
    fn writes(
        &self,
        submission: &Submission,
        keys: &[String],
        now: i64,
        has_rule: bool,
    ) -> Result<Vec<Value>, Failure> {
        let account = self.login().account;
        let write = |action: &str, collection: &str, key: &str, mut record: Value| {
            record["$type"] = collection.into();
            json!({
                "$type": format!("com.atproto.repo.applyWrites#{action}"),
                "collection": collection, "rkey": key, "value": record,
            })
        };
        let choice = |name: &str| submission.settings.get(name).and_then(Value::as_str);
        let warning = choice("content_warning").map(|warning| match warning {
            "suggestive" => "sexual",
            "adult" => "porn",
            "graphic_media" => "graphic-media",
            other => other,
        });
        let mut writes = Vec::new();
        let mut thread: Option<(Value, Value)> = None;
        for (index, (segment, key)) in submission.segments.iter().zip(keys).enumerate() {
            let rich = rich_text(segment.text.trim());
            let mut post = json!({
                // The apps show the posts of a thread by time.
                "text": rich.text, "createdAt": written_at(now + index as i64, submission.version),
            });
            let mut facets = Vec::new();
            for facet in rich.facets {
                let feature = match facet.target {
                    Target::Link(link) => {
                        json!({ "$type": "app.bsky.richtext.facet#link", "uri": link })
                    }
                    Target::Tag(tag) => {
                        json!({ "$type": "app.bsky.richtext.facet#tag", "tag": tag })
                    }
                    Target::Mention(handle) => match lock(&self.mentioned).get(&handle) {
                        Some(Some(did)) => {
                            json!({ "$type": "app.bsky.richtext.facet#mention", "did": did })
                        }
                        // Only text that looks like one.
                        _ => continue,
                    },
                };
                let place = json!({ "byteStart": facet.range.start, "byteEnd": facet.range.end });
                facets.push(json!({ "index": place, "features": [feature] }));
            }
            if !facets.is_empty() {
                post["facets"] = facets.into();
            }
            if let Some(embed) = embed(&segment.media) {
                post["embed"] = embed;
            }
            if let Some(warning) = warning {
                post["labels"] = json!({
                    "$type": "com.atproto.label.defs#selfLabels", "values": [{ "val": warning }],
                });
            }
            if let Some((root, parent)) = &thread {
                post["reply"] = json!({ "root": root, "parent": parent });
            }
            let write = write("create", POST, key, post);
            let hash = record::cid(&write["value"]).ok_or_else(nonsense)?;
            let link = json!({ "uri": uri(&account, POST, key), "cid": hash });
            let root = thread.map_or_else(|| link.clone(), |(root, _)| root);
            thread = Some((root, link));
            writes.push(write);
        }
        let first = keys.first().ok_or_else(nonsense)?;
        if let Some(allowed) = allowed(&submission.settings) {
            let gate = json!({
                "post": uri(&account, POST, first), "allow": allowed,
                "createdAt": written_at(now, submission.version),
            });
            let action = if has_rule { "update" } else { "create" };
            writes.push(write(action, REPLIES, first, gate));
        } else if has_rule {
            writes.push(json!({
                "$type": "com.atproto.repo.applyWrites#delete", "collection": REPLIES, "rkey": first,
            }));
        }
        Ok(writes)
    }

    /// Which version of a post is there: this one, its `rival`, or another one.
    pub async fn look(
        &self,
        post: Id,
        content: &Content,
        rival: Option<&Content>,
    ) -> Result<Look, Failure> {
        let amount = |content: &Content| content.segments.len();
        let keys = record::keys(post, amount(content).max(rival.map_or(0, amount)));
        let Some(first) = self.first(&keys).await? else {
            return Ok(Look::Keyed(Vec::new()));
        };
        let parts = |content| self.parts(&keys[..amount(content)], first.at());
        Ok(match rival {
            _ if first.is(content.version()) => Look::Keyed(parts(content)),
            Some(rival) if first.is(rival.version()) => Look::Rival(parts(rival)),
            _ => Look::Other(first.url),
        })
    }

    /// The first of these posts that is there. Bluesky took all posts of an attempt or none, so one is enough to know
    /// which attempt it was, and the user can have deleted the others.
    async fn first(&self, keys: &[String]) -> Result<Option<Written>, Failure> {
        for key in keys {
            if let Some(record) = self.record(POST, key).await? {
                return Ok(Some(Written {
                    time: record["createdAt"].as_str().unwrap_or_default().to_owned(),
                    url: self.address(key),
                }));
            }
        }
        Ok(None)
    }

    fn parts(&self, keys: &[String], at: i64) -> Vec<Part> {
        let account = self.login().account;
        let parts = keys.iter().map(|key| Part {
            id: uri(&account, POST, key),
            url: Some(self.address(key)),
            at,
        });
        parts.collect()
    }

    /// Where people see a post.
    fn address(&self, key: &str) -> String {
        let account = self.login().account;
        format!("https://bsky.app/profile/{account}/post/{key}")
    }

    /// A record of the account. `None` if it is certainly not there. This needs no login.
    async fn record(&self, collection: &str, key: &str) -> Result<Option<Value>, Failure> {
        let Login { account, .. } = self.login();
        let query = [
            ("repo", &*account),
            ("collection", collection),
            ("rkey", key),
        ];
        let ask = async || {
            let login = self.login();
            let url = address(&login.server, "com.atproto.repo.getRecord", &query);
            ask(self.services, &login.secrets(), url).await
        };
        let is_missing = |answer: &http::Answer| code(answer).as_deref() == Some("RecordNotFound");
        let mut answer = ask().await;
        let is_gone = match &answer {
            // The server does not know the account.
            Ok(answer) => !answer.status.is_success() && !is_missing(answer),
            Err(failure) => failure.cause == Cause::Unreachable,
        };
        if is_gone && self.has_moved().await {
            answer = ask().await;
        }
        let answer = answer?;
        if is_missing(&answer) {
            return Ok(None);
        }
        let mut record = check(&answer)?;
        let value = record["value"].take();
        let is_it = record["uri"] == uri(&account, collection, key) && value.is_object();
        is_it.then_some(Some(value)).ok_or_else(nonsense)
    }

    async fn get(&self, name: &str, query: &[(&str, &str)]) -> Result<http::Answer, Failure> {
        self.call(Method::GET, name, query, None).await
    }

    /// Sends a request with the access token.
    async fn send(
        &self,
        method: &Method,
        name: &str,
        query: &[(&str, &str)],
        body: Option<&(&str, Bytes)>,
    ) -> Result<http::Answer, Failure> {
        let login = self.login();
        let url = address(&login.server, name, query);
        let http = &self.services.http;
        let request = http.request(method.clone(), url, "Bearer ", &login.session.access);
        let mut request = self.with_timeout(request.await?, body);
        if let Some((mime, bytes)) = body {
            request = request.header(CONTENT_TYPE, *mime).body(bytes.clone());
        }
        http::send(NAME, SECRET, &login.secrets(), request).await
    }

    /// Sends a request that is not a post. A server that does not accept the token has done nothing, so the request can
    /// go out again with a new one.
    async fn call(
        &self,
        method: Method,
        name: &str,
        query: &[(&str, &str)],
        body: Option<(&str, Bytes)>,
    ) -> Result<http::Answer, Failure> {
        let ask = async || self.send(&method, name, query, body.as_ref()).await;
        let mut answer = ask().await;
        if is_unreachable(&answer) && self.has_moved().await {
            answer = ask().await;
        }
        if is_over(&answer) {
            self.renew().await?;
            answer = ask().await;
        }
        answer
    }

    fn with_timeout(
        &self,
        request: RequestBuilder,
        body: Option<&(&str, Bytes)>,
    ) -> RequestBuilder {
        let length = body.map_or(0, |(_, bytes)| bytes.len() as u64);
        request.timeout(self.services.options.answer_timeout + http::upload_time(length))
    }

    /// Gets another session. Two requests can need one at the same time, and only one of them gets it.
    async fn renew(&self) -> Result<(), Failure> {
        let before = self.login();
        let renewing = self.services.renewing(&before.account);
        let mut next_login = renewing.lock().await;
        let mut now = self.latest(&before).await;
        if now.session == before.session {
            now = self.next_session(now, &mut next_login).await?;
            self.store(&now).await;
        }
        *lock(&self.login) = now;
        Ok(())
    }

    /// The login, with what other requests have changed in it since. Only one of them at a time does that.
    async fn latest(&self, before: &Login) -> Login {
        let stored = self.stored().await.filter(|stored| stored == before);
        stored.unwrap_or_else(|| before.clone())
    }

    /// It logs in again if there is no other way, but not before `next_login`.
    async fn next_session(&self, login: Login, next_login: &mut i64) -> Result<Login, Failure> {
        let url = address(&login.server, "com.atproto.server.refreshSession", &[]);
        let http = &self.services.http;
        let refresh = &login.session.refresh;
        let request = http.request(Method::POST, url, "Bearer ", refresh).await?;
        let request = self.with_timeout(request, None);
        let answer = http::send(NAME, SECRET, &login.secrets(), request).await;
        if is_over(&answer) {
            // Nobody used it for months, the account has moved, or the user has deleted the app password.
            let until = *next_login;
            if until > unix_now() {
                let message =
                    "Bluesky did not answer the last login, so Piggy waits before the next one.";
                return Err(Failure::new(Cause::Limited { until }, message));
            }
            let login = log_in(self.services, &login.account, &login.handle, login.password).await;
            if let Some(until) = login.as_ref().err().and_then(Failure::retry_at) {
                *next_login = until;
            }
            return login;
        }
        let session = read(check(&answer?)?)?;
        Ok(Login { session, ..login })
    }

    /// Whether the account is on another server than Piggy thought. If it is, Piggy uses that one from now on.
    async fn has_moved(&self) -> bool {
        let before = self.login();
        let Ok(server) = find_home(self.services, &before.account).await else {
            return false;
        };
        if server == before.server {
            return false;
        }
        self.change(|login| login.server = server).await;
        true
    }

    /// Changes something in the login that no request can lose.
    async fn change(&self, change: impl FnOnce(&mut Login)) {
        let before = self.login();
        let renewing = self.services.renewing(&before.account);
        let _renewing = renewing.lock().await;
        let mut now = self.latest(&before).await;
        change(&mut now);
        self.store(&now).await;
        *lock(&self.login) = now;
    }

    async fn stored(&self) -> Option<Login> {
        if self.is_new {
            return None;
        }
        let channel = channel::id(Service::Direct, &remote_id(&self.login().account));
        let read = self
            .services
            .db
            .call(move |conn| account::login(conn, channel));
        match read.await {
            Ok(Some(super::Login::Bluesky(login))) => Some(login),
            Ok(_) => None,
            Err(error) => {
                tracing::error!("cannot read the login of an account: {error:#}");
                None
            }
        }
    }

    /// Keeps a session for the next request. Without it, Piggy still has the app password.
    async fn store(&self, login: &Login) {
        if self.is_new {
            return;
        }
        let channel = channel::id(Service::Direct, &remote_id(&login.account));
        let login = super::Login::Bluesky(login.clone());
        let stored = self
            .services
            .db
            .call(move |conn| account::renew(conn, channel, login));
        if let Err(error) = stored.await {
            tracing::error!("cannot store the new login of an account: {error:#}");
        }
    }
}

/// A post that is there.
struct Written {
    /// See [`written_at`].
    time: String,
    url: String,
}

impl Written {
    fn is(&self, version: u32) -> bool {
        self.time.ends_with(&mark(version))
    }

    fn at(&self) -> i64 {
        from_iso(&self.time).unwrap_or_else(unix_now)
    }
}

/// When a post was written, with its version in the digits after the milliseconds. So one look shows which version of a
/// post Bluesky has.
fn written_at(milliseconds: i64, version: u32) -> String {
    to_iso_ms(milliseconds).replace('Z', &mark(version))
}

fn mark(version: u32) -> String {
    format!("{version:06}Z")
}

/// Who can reply, if not everybody can.
fn allowed(settings: &Map<String, Value>) -> Option<Value> {
    let rule = |name: &str| Some(json!([{ "$type": format!("{REPLIES}#{name}Rule") }]));
    match settings.get("replies").and_then(Value::as_str) {
        Some("mentioned") => rule("mention"),
        Some("following") => rule("following"),
        Some("followers") => rule("follower"),
        Some("nobody") => Some(json!([])),
        _ => None,
    }
}

fn remote_id(account: &str) -> String {
    format!("{PLATFORM} {account}")
}

fn uri(account: &str, collection: &str, key: &str) -> String {
    format!("at://{account}/{collection}/{key}")
}

/// Such as `https://bsky.social/xrpc/com.atproto.server.getSession`.
fn address(server: &Url, method: &str, query: &[(&str, &str)]) -> Url {
    let mut url = server.clone();
    url.set_path(&format!("/xrpc/{method}"));
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query);
    }
    url
}

/// Asks something that everybody can ask. `secrets` are the ones that the server knows from other requests.
async fn ask(services: &Services, secrets: &[&ApiKey], url: Url) -> Result<http::Answer, Failure> {
    let request = services.http.without_key(Method::GET, url).await?;
    let request = request.timeout(services.options.answer_timeout);
    http::send(NAME, SECRET, secrets, request).await
}

/// What a post says about its files.
fn embed(media: &[Media]) -> Option<Value> {
    let described = |file: &Media| {
        let mut embed = file.file.embed.clone();
        embed["alt"] = file.alt_text.trim().into();
        embed
    };
    let first = media.first()?;
    if first.is_video {
        let mut video = described(first);
        video["$type"] = "app.bsky.embed.video".into();
        return Some(video);
    }
    let images = media.iter().map(described);
    if media.len() <= FEW_IMAGES {
        let images: Vec<Value> = images.collect();
        return Some(json!({ "$type": "app.bsky.embed.images", "images": images }));
    }
    let images = images.map(|mut image| {
        image["$type"] = "app.bsky.embed.gallery#image".into();
        image
    });
    let images: Vec<Value> = images.collect();
    Some(json!({ "$type": "app.bsky.embed.gallery", "items": images }))
}

async fn read_video(file: &File) -> Result<Video, Failure> {
    let path = file.path.clone();
    let video = tokio::task::spawn_blocking(move || video::read(&path)).await;
    let video = video.map_err(std::io::Error::other).flatten();
    video.map_err(|error| http::unreadable(file, &error))
}

/// What a post says about a video. Without its shape, the apps would cut it.
fn shaped(video: &Value, size: Option<(u32, u32)>) -> Value {
    let mut embed = json!({ "video": video });
    if let Some((width, height)) = size {
        embed["aspectRatio"] = json!({ "width": width, "height": height });
    }
    embed
}

/// What the video service does with a video.
enum Job {
    /// The video as it goes into the post.
    Done(Value),
    /// What to ask for.
    Running(String),
}

fn video_job(answer: &http::Answer) -> Result<Job, Failure> {
    let body = answer.json(NAME)?;
    // The schema and the guide of Bluesky disagree about this.
    let job = body.get("jobStatus").unwrap_or(&body);
    // This also comes with the error that the service knows the video already.
    if let Some(blob) = job.get("blob").filter(|blob| blob.is_object()) {
        return Ok(Job::Done(blob.clone()));
    }
    if job["state"] == "JOB_STATE_FAILED" || !answer.status.is_success() {
        let mut texts = ["message", "error"]
            .iter()
            .filter_map(|key| job[key].as_str());
        let reason = texts.next().unwrap_or("it does not say why");
        let reason = http::shorten(reason);
        return Err(Failure::refused(format!(
            "Bluesky could not convert a video of this post: {reason}"
        )));
    }
    let id = job["jobId"].as_str().ok_or_else(nonsense)?;
    Ok(Job::Running(id.to_owned()))
}

/// The name of an error: <https://atproto.com/specs/xrpc#error-responses>
fn error_name(answer: &http::Answer) -> Option<String> {
    let body: Value = serde_json::from_str(&answer.body).ok()?;
    let name = body.get("error")?.as_str()?;
    (!answer.status.is_success()).then(|| name.to_owned())
}

/// The name of an error that is about the request.
fn code(answer: &http::Answer) -> Option<String> {
    error_name(answer).filter(|_| answer.status == StatusCode::BAD_REQUEST)
}

/// Whether the server does not accept the session any more.
fn is_over(answer: &Result<http::Answer, Failure>) -> bool {
    match answer {
        Ok(answer) => {
            let code = code(answer);
            ["ExpiredToken", "InvalidToken"]
                .map(Some)
                .contains(&code.as_deref())
        }
        Err(failure) => failure.cause == Cause::Unauthorized,
    }
}

fn is_unreachable(answer: &Result<http::Answer, Failure>) -> bool {
    matches!(answer, Err(failure) if failure.cause == Cause::Unreachable)
}

fn check(answer: &http::Answer) -> Result<Value, Failure> {
    if answer.status.is_success() {
        return answer.json(NAME);
    }
    Err(refused(answer))
}

fn refused(answer: &http::Answer) -> Failure {
    Failure::refused(match answer.reason() {
        Some(reason) => format!("Bluesky refused this: {reason}"),
        None => format!("Bluesky refused this ({}).", answer.status),
    })
}

fn read<T: DeserializeOwned>(answer: Value) -> Result<T, Failure> {
    serde_json::from_value(answer).map_err(|_| nonsense())
}

fn nonsense() -> Failure {
    Failure::unclear("Bluesky gave an answer that makes no sense.")
}

#[cfg(test)]
mod tests {
    use image::{ImageFormat, Rgb, RgbImage};
    use rusqlite::Connection;
    use tokio::time::timeout;

    use super::*;
    use crate::db::Db;

    /// Nobody can stop the work on an image, and it needs its memory until the end.
    #[tokio::test]
    async fn the_next_image_waits_for_one_that_nobody_wants_any_more() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo");
        let noise = |x: u32, y: u32| (x * 7 + y * 13).wrapping_mul(2_654_435_761).to_be_bytes();
        // Drawing this takes a while.
        let photo = RgbImage::from_fn(900, 800, |x, y| {
            let [red, green, blue, _] = noise(x, y);
            Rgb([red, green, blue])
        });
        photo.save_with_format(&path, ImageFormat::Png).unwrap();
        let size = std::fs::metadata(&path).unwrap().len();
        assert!(size > MAX_IMAGE as u64);
        let mime = "image/png".into();
        let file = File {
            path,
            mime,
            ..File::default()
        };

        let db = Db::new(Connection::open_in_memory().unwrap());
        let services = Services::new(crate::tests::services(), db);
        let login = json!({
            "server": "https://example.com", "account": "did:plc:bakery", "handle": "bakery.example.com",
            "password": "", "session": { "access": "", "refresh": "" },
        });
        let bluesky = Bluesky::new(&services, serde_json::from_value(login).unwrap());
        let result = timeout(Duration::ZERO, bluesky.photo(&file)).await;
        assert!(result.is_err());
        assert!(services.drawing.try_lock().is_err());
        // It lets the next one in when it is done.
        let next = timeout(Duration::from_secs(30), services.drawing.lock()).await;
        assert!(next.is_ok());
    }

    #[test]
    fn a_handle_can_be_copied_from_anywhere() {
        for text in [
            "bakery.bsky.social",
            " @Bakery.bsky.social\n",
            "\u{202A}@bakery.bsky.social\u{202C}",
            "https://bsky.app/profile/bakery.bsky.social",
            "bsky.app/profile/bakery.bsky.social/post/3n5v4mr462222?a=b",
        ] {
            let handle = read_handle(text);
            assert_eq!(handle.as_deref(), Some("bakery.bsky.social"), "{text}");
        }
        for text in [
            "",
            "@",
            "bakery",
            "me@example.com",
            "bakery..social",
            "https://bsky.app/profile/",
            "https://example.com",
            "bakery.bsky.social/a",
        ] {
            assert_eq!(read_handle(text), None, "{text}");
        }
    }

    #[test]
    fn the_password_of_the_account_is_not_an_app_password() {
        let is_one = |text: &str| is_app_password(&ApiKey(text.into()));
        assert!(is_one("abcd-ef2h-ijkl-mnop"));
        for text in [
            "",
            "secret",
            "abcd-efgh-ijkl",
            "abcd-efgh-ijkl-mno!",
            "abcde-fgh-ijkl-mnop",
        ] {
            assert!(!is_one(text), "{text}");
        }
    }

    #[test]
    fn an_app_password_only_goes_to_a_server_with_a_name() {
        let directory = Url::parse("https://plc.directory").unwrap();
        let server = |address| server_at(address, &directory).map(String::from);
        for address in ["https://pds.example.com", "https://pds.example.com/a?b=c"] {
            let expected = "https://pds.example.com/";
            assert_eq!(server(address).as_deref(), Some(expected), "{address}");
        }
        // Somebody can have a server at home.
        assert!(server("https://nas.home.arpa:8443").is_some());
        for address in [
            "",
            "http://pds.example.com",
            "http://localhost:2583",
            "http://127.0.0.1:2583",
            "https://127.0.0.1",
            "https://192.168.1.5",
            "https://2130706433",
            "https://[::1]:2583",
            "https://me:secret@pds.example.com",
            "ftp://pds.example.com",
        ] {
            assert_eq!(server(address), None, "{address}");
        }
        let directory = Url::parse("http://127.0.0.1:2582").unwrap();
        assert!(server_at("http://127.0.0.1:2583", &directory).is_some());
        assert!(server_at("http://pds.example.com", &directory).is_none());
    }

    #[test]
    fn a_document_is_only_loaded_from_where_it_can_be() {
        let directory = Url::parse("https://plc.directory").unwrap();
        for (account, address) in [
            (
                "did:plc:abc234",
                Some("https://plc.directory/did:plc:abc234"),
            ),
            (
                "did:web:example.com",
                Some("https://example.com/.well-known/did.json"),
            ),
            ("did:web:example.com%3A80", None),
            ("did:web:me@example.com", None),
            ("did:web:example.com:a", None),
            ("did:plc:../a", None),
            ("did:plc:", None),
            ("did:key:abc", None),
            ("example.com", None),
        ] {
            let found = document_address(&directory, account);
            assert_eq!(found.as_ref().map(Url::as_str), address, "{account}");
        }
    }
}
