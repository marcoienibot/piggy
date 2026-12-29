//! Postiz: <https://docs.postiz.com/public-api>. The owner can run it themselves, so its address is not
//! known, and its version can be an old one.

use piggy_rules::Service;
use reqwest::{
    Method, RequestBuilder, StatusCode,
    header::CONTENT_TYPE,
    multipart::{Form, Part},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use url::Url;

use super::{
    Account, ApiKey, Candidate, Cause, Failure, File, Found, Known, Media, RemoteFile, Services,
    Status, Submission, html, http,
};
use crate::{
    channel::{Channel, Param, Reminders, State, Stored, Tool},
    delivery::Attempt,
    time::{from_iso, to_iso, unix_now},
};

pub struct Postiz<'a> {
    pub services: &'a Services,
    pub key: ApiKey,
    /// Of the public API, without a slash at the end.
    pub url: Url,
}

const DAY: i64 = 24 * 60 * 60;
/// Part of everything that Postiz says if a post may be online although a network did not confirm it.
const UNCONFIRMED: &str = "before posting again";
const NOT_CONFIRMED: &str = "Postiz sent it, but could not confirm that it was published.";
/// Part of what Postiz says if it lost the connection to a network before it sent the post, or after that.
const DISCONNECTED: &str = "needs to be reconnected";
const NOT_EXPLAINED: &str =
    "Postiz had a problem with it and does not say which, so it may be online anyway.";
const PARTLY: &str =
    "Postiz had a problem with it, so a part of it, such as a reply, may be missing.";
/// In seconds.
const SAME_MOMENT: i64 = 15 * 60;

#[derive(Deserialize)]
struct Integration {
    id: String,
    name: String,
    identifier: String,
    #[serde(default)]
    disabled: bool,
    #[serde(default, rename = "refreshNeeded")]
    refresh_needed: bool,
    profile: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    /// `false` if there is no limit.
    max_length: Option<Value>,
    /// A sentence if there are none.
    settings: Option<Value>,
    #[serde(default)]
    tools: Vec<RemoteTool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteTool {
    method_name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    data_schema: Vec<RemoteParam>,
}

#[derive(Deserialize)]
struct RemoteParam {
    key: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
struct Output<T> {
    output: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Created {
    post_id: String,
}

#[derive(Deserialize)]
struct Posts {
    posts: Vec<RemotePost>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemotePost {
    id: String,
    #[serde(default)]
    content: String,
    publish_date: String,
    #[serde(rename = "releaseURL")]
    release_url: Option<String>,
    state: String,
    error: Option<String>,
    integration: IntegrationId,
}

#[derive(Deserialize)]
struct IntegrationId {
    id: String,
}

/// Finds the public API of the Postiz at an address. That can be the address of the web app, or of the
/// API as the docs of Postiz write it.
pub async fn find(services: &Services, key: &ApiKey, address: &str) -> Result<Url, Failure> {
    let mut address = parse(address).ok_or_else(|| {
        Failure::refused("Enter the address of your Postiz, such as https://postiz.example.com.")
    })?;
    let path = address.path().trim_end_matches('/');
    let path = path.trim_end_matches("/public/v1").to_owned();
    let mut problem = nonsense();
    for api in ["/public/v1", "/api/public/v1"] {
        address.set_path(&format!("{path}{api}"));
        let postiz = Postiz {
            services,
            key: key.clone(),
            url: address.clone(),
        };
        match postiz.is_connected().await {
            Ok(()) => return Ok(address),
            Err(failure) if matches!(failure.cause, Cause::Unreachable | Cause::Unauthorized) => {
                return Err(failure);
            }
            Err(failure) => problem = failure,
        }
    }
    Err(problem)
}

fn parse(address: &str) -> Option<Url> {
    let address = address.trim();
    let address = if address.contains("://") {
        address.to_owned()
    } else if address.starts_with("localhost") || address.starts_with("127.") {
        format!("http://{address}")
    } else {
        format!("https://{address}")
    };
    let mut url = Url::parse(&address).ok()?;
    url.set_query(None);
    url.set_fragment(None);
    let is_plain = url.username().is_empty() && url.password().is_none();
    (matches!(url.scheme(), "http" | "https") && url.has_host() && is_plain).then_some(url)
}

impl Postiz<'_> {
    async fn is_connected(&self) -> Result<(), Failure> {
        let no_postiz = || Failure::refused("There is no Postiz at this address.");
        let request = self
            .request(Method::GET, self.address(&["is-connected"]))
            .await?;
        let answer = self.send(request).await?;
        let answer: Value = serde_json::from_str(&answer.body).map_err(|_| no_postiz())?;
        if answer["connected"] == true {
            Ok(())
        } else {
            Err(no_postiz())
        }
    }

    /// Costs one request for each channel, and two more.
    pub async fn account(&self) -> Result<Account, Failure> {
        let integrations: Vec<Integration> = self.get(&["integrations"]).await?;
        let mut channels = Vec::new();
        for integration in integrations {
            let path = ["integration-settings", &integration.id];
            let settings: Option<Output<Settings>> = known(self.get(&path).await)?;
            channels.push(integration.store(settings.map(|settings| settings.output)));
        }
        let me: Option<Value> = known(self.get(&["me"]).await)?;
        let name = me.and_then(|me| Some(me["organization"]["name"].as_str()?.to_owned()));
        Ok(Account { name, channels })
    }

    pub async fn upload(&self, file: &File) -> Result<RemoteFile, Failure> {
        #[derive(Deserialize)]
        struct Uploaded {
            id: String,
            path: String,
        }
        let body = http::read(file, 0, file.size).await?;
        let part = Part::stream_with_length(body, file.size).file_name(file.name.clone());
        let part = part.mime_str(&file.mime).map_err(|_| nonsense())?;
        let request = self
            .request(Method::POST, self.address(&["upload"]))
            .await?;
        let timeout = self.services.options.answer_timeout + http::upload_time(file.size);
        let request = request
            .timeout(timeout)
            .multipart(Form::new().part("file", part));
        let uploaded: Uploaded = self.answer(request).await?;
        Ok(RemoteFile {
            id: uploaded.id,
            path: Some(uploaded.path),
        })
    }

    pub async fn create(&self, submission: &Submission) -> Result<String, Failure> {
        // Postiz only limits this, to 90 posts an hour.
        self.services.check_limit(Service::Postiz)?;
        let request = self.request(Method::POST, self.address(&["posts"])).await?;
        let request = request
            .header(CONTENT_TYPE, "application/json")
            .body(body(submission).to_string());
        let created: Result<Vec<Created>, Failure> = self.answer(request).await;
        self.services.note_limit(Service::Postiz, &created);
        let created = created?.into_iter().next();
        created.map(|post| post.post_id).ok_or_else(nonsense)
    }

    /// It is fine if it is gone already.
    pub async fn delete(&self, id: &str) -> Result<(), Failure> {
        let request = self
            .request(Method::DELETE, self.address(&["posts", id]))
            .await?;
        let answer = self.send(request).await?;
        if answer.status == StatusCode::NOT_FOUND {
            return Ok(());
        }
        // It says so with a 200.
        if self.check(&answer)?["error"] == true {
            return Err(Failure::refused("Postiz could not delete the post."));
        }
        Ok(())
    }

    /// Costs one request, and one more if a post is not where Piggy expects it.
    pub async fn statuses(&self, posts: &[Known]) -> Result<Vec<Status>, Failure> {
        let times = || posts.iter().map(|post| post.due_at);
        let (Some(first), Some(last)) = (times().min(), times().max()) else {
            return Ok(Vec::new());
        };
        let is_there = |found: &[RemotePost]| {
            let mut posts = posts.iter();
            posts.all(|post| found.iter().any(|other| other.id == post.id))
        };
        let mut found = self.posts(first - DAY, last + DAY).await?;
        if !is_there(&found) {
            // The user can move a post to any day.
            found = self.posts(first - 365 * DAY, last + 730 * DAY).await?;
        }
        let status = |known: &Known| {
            let post = found.iter().find(|other| other.id == known.id);
            post.map_or(Status::Missing, |post| post.status(known.is_many))
        };
        Ok(posts.iter().map(status).collect())
    }

    pub async fn candidates(&self, channel: &Stored, attempt: &Attempt) -> Result<Found, Failure> {
        let (time, same) = match attempt.due_at {
            Some(due_at) => (due_at, 60),
            None => (attempt.submitted_at, SAME_MOMENT),
        };
        // The user can move a post to any day.
        let posts = self
            .posts(attempt.submitted_at - DAY, time + 365 * DAY)
            .await?;
        let posts = posts
            .into_iter()
            .filter(|post| post.integration.id == channel.remote_id && post.state != "DRAFT");
        let candidates = posts.map(|post| Candidate {
            same_time: from_iso(&post.publish_date).is_some_and(|date| (date - time).abs() <= same),
            text: html::to_text(&post.content),
            id: post.id,
        });
        Ok(Found {
            posts: candidates.collect(),
            is_all: true,
        })
    }

    /// Asks the network of a channel for something, such as the flairs of a subreddit.
    pub async fn look_up(
        &self,
        channel: &str,
        tool: &str,
        data: &Map<String, Value>,
    ) -> Result<Value, Failure> {
        let request = self
            .request(
                Method::POST,
                self.address(&["integration-trigger", channel]),
            )
            .await?;
        let request = request
            .header(CONTENT_TYPE, "application/json")
            .body(json!({ "methodName": tool, "data": data }).to_string());
        let answer: Result<Output<Value>, Failure> = self.answer(request).await;
        match answer {
            Ok(answer) => Ok(answer.output),
            Err(failure) if failure.cause == Cause::Unauthorized => Err(Failure::refused(
                "Postiz has lost access to this channel. Connect it again in Postiz.",
            )),
            Err(failure) => Err(failure),
        }
    }

    async fn posts(&self, start: i64, end: i64) -> Result<Vec<RemotePost>, Failure> {
        let mut url = self.address(&["posts"]);
        url.query_pairs_mut()
            .append_pair("startDate", &to_iso(start))
            .append_pair("endDate", &to_iso(end));
        let posts: Posts = self.answer(self.request(Method::GET, url).await?).await?;
        Ok(posts.posts)
    }

    async fn get<T: DeserializeOwned>(&self, path: &[&str]) -> Result<T, Failure> {
        let request = self.request(Method::GET, self.address(path)).await?;
        self.answer(request).await
    }

    fn address(&self, path: &[&str]) -> Url {
        let mut url = self.url.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.extend(path);
        }
        url
    }

    async fn request(&self, method: Method, url: Url) -> Result<RequestBuilder, Failure> {
        let http = &self.services.http;
        let request = http.request(method, url, "", &self.key).await?;
        Ok(request.timeout(self.services.options.answer_timeout))
    }

    async fn send(&self, request: RequestBuilder) -> Result<http::Answer, Failure> {
        http::send(Service::Postiz, &self.key, request).await
    }

    async fn answer<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T, Failure> {
        let answer = self.send(request).await?;
        serde_json::from_value(self.check(&answer)?).map_err(|_| nonsense())
    }

    fn check(&self, answer: &http::Answer) -> Result<Value, Failure> {
        if answer.status.is_success() {
            return answer.json(Service::Postiz);
        }
        Err(Failure::refused(match answer.reason() {
            Some(reason) => format!("Postiz refused this: {reason}"),
            None => format!("Postiz refused this ({}).", answer.status),
        }))
    }
}

/// `None` if this version of Postiz does not know the answer.
fn known<T>(answer: Result<T, Failure>) -> Result<Option<T>, Failure> {
    match answer {
        Err(failure) if failure.cause == Cause::Refused => Ok(None),
        answer => answer.map(Some),
    }
}

fn nonsense() -> Failure {
    Failure::unclear("Postiz gave an answer that makes no sense.")
}

impl Integration {
    fn store(self, settings: Option<Settings>) -> Stored {
        let (state, note) = if self.disabled {
            let note = "This channel is turned off in Postiz.";
            (State::Reconnect, Some(note.to_owned()))
        } else if self.refresh_needed {
            let note = "Postiz has lost access to this channel. Connect it again in Postiz.";
            (State::Reconnect, Some(note.to_owned()))
        } else {
            (State::Ready, None)
        };
        let handle = self
            .profile
            .map(|profile| profile.trim_start_matches('@').to_owned());
        let limit = settings.as_ref().and_then(|settings| {
            let limit = settings.max_length.as_ref()?.as_u64()?;
            u32::try_from(limit).ok().filter(|limit| *limit > 0)
        });
        let (schema, tools) = settings.map_or_else(Default::default, |settings| {
            // Mentions belong to the text, which Piggy sends as it is.
            let tools = settings
                .tools
                .into_iter()
                .filter(|tool| tool.method_name != "mention");
            (
                settings.settings.filter(Value::is_object),
                tools.map(RemoteTool::store).collect(),
            )
        });
        Stored {
            remote_id: self.id,
            organization: None,
            channel: Channel {
                service: Service::Postiz,
                platform: self.identifier,
                name: self.name,
                handle: handle.filter(|handle| !handle.is_empty()),
                kind: None,
                state,
                note,
                text_limit: limit,
                reminders: Reminders::Never,
                default_reminder: false,
                slots: None,
                boards: None,
                schema,
                tools,
                defaults: Map::new(),
            },
        }
    }
}

impl RemoteTool {
    fn store(self) -> Tool {
        let params = self.data_schema.into_iter().map(|param| Param {
            key: param.key,
            description: param.description,
        });
        Tool {
            name: self.method_name,
            description: self.description,
            params: params.collect(),
        }
    }
}

impl RemotePost {
    fn status(&self, is_many: bool) -> Status {
        // It joins the links to several communities with commas.
        let url = self.release_url.as_deref().unwrap_or_default();
        let url = url.split(",http").next().filter(|url| !url.is_empty());
        let url = url.map(str::to_owned);
        let reason = self.error.as_deref().map(http::shorten);
        let reason = reason.filter(|reason| !reason.is_empty());
        match &*self.state {
            "QUEUE" => Status::Waiting {
                due_at: from_iso(&self.publish_date),
            },
            "PUBLISHED" => Status::Published {
                at: None,
                url,
                problem: None,
            },
            // The first post of a thread is online, and something failed after that.
            "ERROR" if url.is_some() => Status::Published {
                at: None,
                url,
                problem: Some(match reason {
                    Some(reason) => format!("{PARTLY} It says: {reason}"),
                    None => PARTLY.into(),
                }),
            },
            "ERROR" => match reason {
                Some(reason) if reason.contains(UNCONFIRMED) => {
                    Status::Unclear(NOT_CONFIRMED.into())
                }
                Some(reason) if reason.contains(DISCONNECTED) => Status::Unclear(format!(
                    "Postiz says: {reason} It says the same if the post is online, but it could not check that."
                )),
                // The first ones can be online. Postiz stops at the one that fails.
                Some(reason) if is_many => {
                    Status::Unclear(format!("Postiz could not publish all of it ({reason})."))
                }
                Some(reason) => Status::Failed(format!("Postiz could not publish it: {reason}")),
                // It says the same about errors that it does not know.
                None => Status::Unclear(NOT_EXPLAINED.into()),
            },
            "DRAFT" => Status::Failed(
                "It is only a draft in Postiz now, so it will not be published.".into(),
            ),
            _ => Status::Publishing,
        }
    }
}

/// <https://docs.postiz.com/public-api/posts/create>
fn body(submission: &Submission) -> Value {
    let Submission { channel, .. } = submission;
    let image = |media: &Media| {
        let mut image = json!({ "id": media.file.id, "path": media.file.path });
        if !media.alt_text.trim().is_empty() {
            image["alt"] = media.alt_text.clone().into();
        }
        image
    };
    let segments = submission.segments.iter().map(|segment| {
        let images: Vec<Value> = segment.media.iter().map(image).collect();
        json!({ "content": html::from_text(&segment.text), "image": images })
    });
    let segments: Vec<Value> = segments.collect();
    let mut settings = submission.settings.clone();
    settings.insert("__type".into(), channel.channel.platform.clone().into());
    json!({
        "type": if submission.due_at.is_some() { "schedule" } else { "now" },
        "date": to_iso(submission.due_at.unwrap_or_else(unix_now)),
        "shortLink": false,
        "tags": [],
        "posts": [{
            "integration": { "id": channel.remote_id },
            "value": segments,
            "settings": settings,
        }],
    })
}
