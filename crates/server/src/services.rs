//! Buffer and Postiz, which publish the posts. Everything that knows how they work is in here.

pub mod buffer;
mod html;
mod http;
pub mod postiz;

use std::{collections::HashMap, fmt, path::PathBuf, sync::Mutex, time::Duration};

use piggy_rules::Service;
use rusqlite::{
    ToSql,
    types::{Assign, FromSql, FromSqlResult, ValueRef},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::{
    auth::lock,
    channel::Stored,
    delivery::{Attempt, Delivery},
    time::unix_now,
};
use buffer::Buffer;
use http::Http;
use postiz::Postiz;

/// A secret that nothing can print by accident.
#[derive(Clone, PartialEq, Deserialize)]
pub struct ApiKey(String);

impl ApiKey {
    /// `None` if there is nothing in it.
    pub fn trimmed(&self) -> Option<Self> {
        let key = self.0.trim();
        (!key.is_empty()).then(|| Self(key.to_owned()))
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("ApiKey")
    }
}

impl ToSql for ApiKey {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        self.0.to_sql(to)
    }
}

impl FromSql for ApiKey {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        String::column_result(value).map(Self)
    }
}

/// Why a service did not do what it was asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub cause: Cause,
    /// For the user.
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cause {
    /// The request never left.
    Unreachable,
    /// The service did not do it, and will not do it the next time either.
    Refused,
    /// The service does not accept the API key.
    Unauthorized,
    /// Too many requests. The service takes the next one at this time.
    Limited { until: i64 },
    /// The service may have done it.
    Unclear,
}

impl Failure {
    fn new(cause: Cause, message: impl Into<String>) -> Self {
        Self {
            cause,
            message: message.into(),
        }
    }

    pub fn refused(message: impl Into<String>) -> Self {
        Self::new(Cause::Refused, message)
    }

    fn unclear(message: impl Into<String>) -> Self {
        Self::new(Cause::Unclear, message)
    }

    fn unauthorized(service: Service) -> Self {
        let message = format!(
            "{service:?} does not accept the API key any more. Replace it in the settings of Piggy."
        );
        Self::new(Cause::Unauthorized, message)
    }

    fn limited(service: Service, until: i64) -> Self {
        let message =
            format!("{service:?} takes no more requests for now, because there were too many.");
        Self::new(Cause::Limited { until }, message)
    }

    pub fn retry_at(&self) -> Option<i64> {
        match self.cause {
            Cause::Limited { until } => Some(until),
            _ => None,
        }
    }
}

/// What a service says about itself when it is connected.
pub struct Account {
    pub name: Option<String>,
    pub channels: Vec<Stored>,
}

/// A file to upload.
pub struct File {
    pub path: PathBuf,
    /// With the extension of its type, because the services look at it.
    pub name: String,
    pub mime: String,
    pub size: u64,
}

/// What a service calls an uploaded file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteFile {
    pub id: String,
    /// The address, from Postiz.
    pub path: Option<String>,
}

/// A post for one channel.
pub struct Submission {
    pub channel: Stored,
    pub segments: Vec<Segment>,
    pub settings: Map<String, Value>,
    pub reminder: bool,
    /// `None` to publish now.
    pub due_at: Option<i64>,
}

pub struct Segment {
    pub text: String,
    pub media: Vec<Media>,
}

pub struct Media {
    pub file: RemoteFile,
    pub is_video: bool,
    pub alt_text: String,
}

/// A post that the service has.
pub struct Known {
    pub id: String,
    /// When it goes out, as far as Piggy knows.
    pub due_at: i64,
    /// It goes out in parts, one after the other: to several communities, or as several stories.
    pub is_many: bool,
}

impl From<&Delivery> for Known {
    fn from(delivery: &Delivery) -> Self {
        // Reddit, Lemmy and Farcaster.
        let communities = delivery.content.settings.get("subreddit");
        let communities = communities.and_then(Value::as_array);
        // Postiz makes a story of each file, on Facebook.
        let is_story = delivery.content.settings.get("post_type") == Some(&"story".into());
        let files = delivery.content.segments.first();
        let files = files.map_or(0, |segment| segment.media.len());
        Self {
            id: delivery.remote_id.clone().unwrap_or_default(),
            due_at: delivery.time(),
            is_many: communities.is_some_and(|list| list.len() > 1) || (is_story && files > 1),
        }
    }
}

/// What became of a post at the service.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// `due_at` can be another time than Piggy asked for, because the user can change it there.
    Waiting {
        due_at: Option<i64>,
    },
    Publishing,
    Published {
        at: Option<i64>,
        url: Option<String>,
        /// What the user should know about it.
        problem: Option<String>,
    },
    /// The service will not publish it, and this is why.
    Failed(String),
    /// The service does not know either, and this is why.
    Unclear(String),
    Missing,
}

/// A post at the service that could be one that Piggy sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub id: String,
    /// Of the first post of a thread.
    pub text: String,
    /// It goes out when Piggy asked for, as far as the service can tell.
    pub same_time: bool,
}

/// What was found at the service.
pub struct Found {
    pub posts: Vec<Candidate>,
    /// Whether there cannot be another one.
    pub is_all: bool,
}

/// How to use the services.
pub struct Options {
    pub buffer_api: Url,
    pub buffer_uploads: Url,
    /// How long a service can take to answer, once it is reached.
    pub answer_timeout: Duration,
    /// How much of a file goes to Buffer in one request, in bytes.
    pub upload_part: u64,
    /// How long to wait before going on with an interrupted upload.
    pub upload_retry: Duration,
    /// How long to wait before looking for a post, in seconds. The service may still be working on it.
    pub lookup_delay: i64,
}

/// What Piggy knows about the services until it stops.
pub struct Services {
    http: Http,
    options: Options,
    /// A service takes no request before this.
    limited_until: Mutex<HashMap<Service, i64>>,
}

/// What it takes to use a service.
#[derive(Clone, PartialEq)]
pub enum Login {
    Buffer {
        key: ApiKey,
    },
    /// The address is the one of its public API.
    Postiz {
        key: ApiKey,
        url: Url,
    },
}

impl Login {
    pub fn service(&self) -> Service {
        match self {
            Self::Buffer { .. } => Service::Buffer,
            Self::Postiz { .. } => Service::Postiz,
        }
    }
}

impl Services {
    pub fn new(options: Options) -> Self {
        Self {
            http: Http::default(),
            options,
            limited_until: Mutex::default(),
        }
    }

    pub fn client(&self, login: Login) -> Client<'_> {
        match login {
            Login::Buffer { key } => Client::Buffer(Buffer {
                services: self,
                key,
            }),
            Login::Postiz { key, url } => Client::Postiz(Postiz {
                services: self,
                key,
                url,
            }),
        }
    }

    pub fn lookup_delay(&self) -> i64 {
        self.options.lookup_delay
    }

    /// Forgets the limit, because it belongs to another account.
    pub fn forget(&self, service: Service) {
        lock(&self.limited_until).remove(&service);
    }

    /// Fails without a request while the service would refuse it.
    fn check_limit(&self, service: Service) -> Result<(), Failure> {
        match lock(&self.limited_until).get(&service) {
            Some(until) if *until > unix_now() => Err(Failure::limited(service, *until)),
            _ => Ok(()),
        }
    }

    /// Notes the limit, if that is why a request failed.
    fn note_limit<T>(&self, service: Service, result: &Result<T, Failure>) {
        if let Err(failure) = result
            && let Some(until) = failure.retry_at()
        {
            lock(&self.limited_until).insert(service, until);
        }
    }
}

/// A service with the key of the owner. Nothing here sends a request twice, except uploads.
pub enum Client<'a> {
    Buffer(Buffer<'a>),
    Postiz(Postiz<'a>),
}

impl Client<'_> {
    /// The name of the account and its channels. Shows whether the key works.
    pub async fn account(&self) -> Result<Account, Failure> {
        match self {
            Self::Buffer(buffer) => buffer.account().await,
            Self::Postiz(postiz) => postiz.account().await,
        }
    }

    /// Where uploaded files belong to: one that was uploaded for a channel works for every channel with
    /// the same owner.
    pub fn file_owner(&self, channel: &Stored) -> String {
        match self {
            Self::Buffer(_) => channel.organization.clone().unwrap_or_default(),
            Self::Postiz(postiz) => postiz.url.to_string(),
        }
    }

    pub async fn upload(&self, owner: &str, file: &File) -> Result<RemoteFile, Failure> {
        match self {
            Self::Buffer(buffer) => buffer.upload(owner, file).await,
            Self::Postiz(postiz) => postiz.upload(file).await,
        }
    }

    /// Returns the id that the post got.
    pub async fn create(&self, submission: &Submission) -> Result<String, Failure> {
        match self {
            Self::Buffer(buffer) => buffer.create(submission).await,
            Self::Postiz(postiz) => postiz.create(submission).await,
        }
    }

    pub async fn delete(&self, id: &str) -> Result<(), Failure> {
        match self {
            Self::Buffer(buffer) => buffer.delete(id).await,
            Self::Postiz(postiz) => postiz.delete(id).await,
        }
    }

    /// What became of posts, in the same order.
    pub async fn statuses(&self, posts: &[Known]) -> Result<Vec<Status>, Failure> {
        match self {
            Self::Buffer(buffer) => buffer.statuses(posts).await,
            Self::Postiz(postiz) => postiz.statuses(posts).await,
        }
    }

    /// The posts that could be the one that Piggy sent.
    pub async fn candidates(&self, channel: &Stored, attempt: &Attempt) -> Result<Found, Failure> {
        match self {
            Self::Buffer(buffer) => buffer.candidates(channel, attempt).await,
            Self::Postiz(postiz) => postiz.candidates(channel, attempt).await,
        }
    }
}
