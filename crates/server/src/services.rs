//! Buffer and Postiz, which publish the posts, and the networks that Piggy publishes to by itself. Everything
//! that knows how they work is in here.

pub mod buffer;
pub mod direct;
mod html;
mod http;
mod photo;
pub mod postiz;
mod video;

use std::{
    collections::HashMap,
    fmt::{self, Display},
    path::PathBuf,
    pin::Pin,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use piggy_rules::{Rules, Service};
use reqwest::{Method, RequestBuilder};
use rusqlite::{
    ToSql,
    types::{Assign, FromSql, FromSqlResult, ValueRef},
};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value};
use url::Url;

use crate::{
    auth::lock,
    channel::Stored,
    db::Db,
    delivery::{Attempt, Content, Delivery, Draft},
    id::Id,
    time::unix_now,
};
use buffer::Buffer;
use direct::{Direct, Names, Part, Posts, bluesky};
use http::{Http, Hurry};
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

    /// For a login that is stored as JSON. There is no `Serialize`, so that nothing else can write it.
    fn store<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&self.0)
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

/// Who publishes a post. Each of them has its own login, its own limits and its own bad days. It is written as
/// the name that the user knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Outlet {
    /// Buffer or Postiz.
    Service(Service),
    /// A network, for one account of the user.
    Direct {
        channel: Id,
        network: &'static str,
        /// See [`piggy_rules::Rules`].
        shows_posts: bool,
        is_manual: bool,
        takes_ids: bool,
    },
}

impl Outlet {
    /// Who publishes to a channel.
    pub fn new(service: Service, channel: Id, platform: &str) -> Self {
        if service != Service::Direct {
            return Self::Service(service);
        }
        let rules = piggy_rules::find(service, platform);
        Self::Direct {
            channel,
            network: rules.map_or("the network", |rules| rules.platform.name),
            shows_posts: rules.is_none_or(|rules| rules.shows_posts),
            is_manual: rules.is_some_and(Rules::is_manual),
            takes_ids: platform == bluesky::PLATFORM,
        }
    }

    /// Where a post is that arrived there.
    pub fn place(self) -> String {
        match self {
            Self::Service(service) => format!("in {service}"),
            Self::Direct { network, .. } => format!("on {network}"),
        }
    }

    /// It publishes a post as soon as it gets it, so Piggy keeps the post until it is due.
    pub fn is_direct(self) -> bool {
        matches!(self, Self::Direct { .. })
    }

    /// Whether Piggy can look there for a post that got no clear answer. Otherwise only the user can.
    pub fn can_look(self) -> bool {
        match self {
            Self::Service(_) => true,
            Self::Direct { shows_posts, .. } => shows_posts,
        }
    }

    /// Piggy never sends anything there. When a post is due, it waits for the user, who publishes it by hand.
    pub fn is_manual(self) -> bool {
        matches!(
            self,
            Self::Direct {
                is_manual: true,
                ..
            }
        )
    }

    /// Piggy chooses the ids of the posts there, and a post always has the same. The network refuses a second one with
    /// that id, also if something else is in it, and it always knows whether there is one.
    pub fn takes_ids(self) -> bool {
        matches!(
            self,
            Self::Direct {
                takes_ids: true,
                ..
            }
        )
    }
}

impl From<Service> for Outlet {
    fn from(service: Service) -> Self {
        Self::Service(service)
    }
}

impl Display for Outlet {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Service(service) => service.fmt(f),
            Self::Direct { network, .. } => f.write_str(network),
        }
    }
}

/// Why a service did not do what it was asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub cause: Cause,
    /// For the user.
    pub message: String,
    /// The login does not work any more, whatever became of the request.
    pub is_locked_out: bool,
    /// Where another version of the post is, if there is one.
    pub other: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cause {
    /// The request never left.
    Unreachable,
    /// The service did not do it, and will not do it the next time either.
    Refused,
    /// The service does not accept the login.
    Unauthorized,
    /// Piggy did not send it, because the post was taken back or the login changed. See [`MayGo`].
    Unwanted,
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
            is_locked_out: cause == Cause::Unauthorized,
            other: None,
        }
    }

    pub fn refused(message: impl Into<String>) -> Self {
        Self::new(Cause::Refused, message)
    }

    pub fn unwanted(message: impl Into<String>) -> Self {
        Self::new(Cause::Unwanted, message)
    }

    pub fn unclear(message: impl Into<String>) -> Self {
        Self::new(Cause::Unclear, message)
    }

    /// `secret` is what the service calls the key.
    fn unauthorized(service: impl Display, secret: &str) -> Self {
        let message = format!(
            "{service} does not accept the {secret} any more. Replace it in the settings of Piggy."
        );
        Self::new(Cause::Unauthorized, message)
    }

    fn limited(service: impl Display, until: i64) -> Self {
        let message =
            format!("{service} takes no more requests for now, because there were too many.");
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
#[cfg_attr(test, derive(Default))]
pub struct File {
    pub path: PathBuf,
    /// With the extension of its type, because the services look at it.
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// For networks that want it together with the file.
    pub alt_text: String,
}

/// What a service calls an uploaded file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RemoteFile {
    pub id: String,
    /// The address, from Postiz.
    pub path: Option<String>,
    /// What a post on Bluesky says about the file, instead of an id.
    #[serde(default)]
    pub embed: Value,
}

/// A post for one channel.
pub struct Submission {
    pub post: Id,
    /// What a network recognizes the post by, if it does not take ids. See [`Delivery::key`].
    pub key: Id,
    /// Tells it from another version of the post. See [`Content::version`].
    pub version: u32,
    pub channel: Stored,
    pub segments: Vec<Segment>,
    pub settings: Map<String, Value>,
    pub reminder: bool,
    /// `None` to publish now.
    pub due_at: Option<i64>,
    /// Nobody wants it any more after this.
    pub until: i64,
    /// What a network has published of it, by the ids that it gave.
    pub parts: Vec<String>,
    /// The id of the draft. See [`Delivery::draft`].
    pub draft: Option<String>,
}

/// Has the last word right before a request that changes something. It fails if nobody wants that any more.
pub type MayGo<'a> =
    dyn Fn() -> Pin<Box<dyn Future<Output = Result<(), Failure>> + Send + 'a>> + Sync + 'a;

/// A draft that a network has now.
pub struct Written {
    pub draft: Draft,
    /// Why it cannot be published like this, if that is so.
    pub problem: Option<Failure>,
}

impl Submission {
    /// How long a network that gets the files together with the post may take.
    fn time_left(&self) -> Result<Duration, Failure> {
        let left = Duration::from_secs((self.until - unix_now()).max(0) as u64);
        if left.is_zero() {
            return Err(Failure::refused("It is too late for this now."));
        }
        Ok(left)
    }
}

pub struct Segment {
    pub text: String,
    pub media: Vec<Media>,
}

pub struct Media {
    pub file: RemoteFile,
    /// The one on this server, for networks that get it together with the post.
    pub local: File,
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
    /// It has as many files, and whatever else Piggy can compare. `true` if the service does not say it.
    pub fits: bool,
}

/// The answer to a submission.
#[derive(Clone)]
pub enum Created {
    /// The service has the whole post, and calls it this.
    Held(String),
    /// A network has published the next posts of the thread, at least one. Some also say what the account is called now.
    Out(Vec<Part>, Option<Names>),
    /// The network did nothing, because it knows the channel by this id now. See [`Stored::organization`].
    Moved(String),
}

/// What was found at the service.
pub struct Found {
    pub posts: Vec<Candidate>,
    /// Whether there cannot be another one.
    pub is_all: bool,
}

/// Where to look for a post that got no clear answer.
pub enum Look {
    Held(Found),
    Out(Posts),
    /// The posts of the thread that are certainly there. Piggy knows their ids, so there is nothing to compare, and the
    /// others are certainly not there.
    Keyed(Vec<Part>),
    /// The posts of the other attempt, which are there instead.
    Rival(Vec<Part>),
    /// A version of the post that is neither of the two is there, at this address.
    Other(String),
    /// The draft of the attempt is not there any more. So nothing became of it, but a later attempt can have made
    /// another one.
    Gone,
    /// Only the user can tell. Why that is so follows the name of the network.
    Unsure(&'static str),
    /// Nowhere. See [`Outlet::can_look`].
    Never,
}

/// How to use the services.
pub struct Options {
    pub buffer_api: Url,
    pub buffer_uploads: Url,
    /// Knows which account has a handle.
    pub bluesky_api: Url,
    /// Knows the server of each account.
    pub bluesky_directory: Url,
    /// Converts videos for Bluesky.
    pub bluesky_video: Url,
    pub telegram_api: Url,
    pub discord_api: Url,
    pub devto_api: Url,
    /// How long a service can take to answer, once it is reached.
    pub answer_timeout: Duration,
    /// The same for something that somebody waits for. See [`Services::hurry`].
    pub login_answer_timeout: Duration,
    /// How long all requests of that can take together.
    pub login_timeout: Duration,
    /// How much of a file goes to Buffer in one request, in bytes.
    pub upload_part: u64,
    /// How long to wait before going on with an interrupted upload, or before asking again whether a network is
    /// done with a file.
    pub upload_retry: Duration,
    /// How long to wait before every change at Dev.to.
    pub devto_pause: Duration,
    /// How long to wait before looking for a post, in seconds. The service may still be working on it.
    pub lookup_delay: i64,
    /// How long to wait before trying again to publish a post by itself, in seconds.
    pub retry_delay: i64,
    /// How long a thread waits between two posts on a network that wants that. A chat on Telegram takes about one message
    /// per second: <https://core.telegram.org/bots/faq#broadcasting-to-users>. Discord does not say how many it takes, but
    /// asks for a pause after a few.
    pub message_pause: Duration,
    /// How long to wait before telling the user about a problem. The other channels of the post often have one too.
    pub notice_delay: Duration,
}

/// What Piggy knows about the services until it stops.
pub struct Services {
    http: Http,
    options: Options,
    /// A service takes no request before this.
    limited_until: Mutex<HashMap<Service, i64>>,
    /// For the logins that a network renews.
    db: Db,
    /// Held while the login of an account is renewed. The keys are what the network calls the accounts, and each value
    /// is when Piggy may log in with the password again.
    renewing: Mutex<HashMap<String, Arc<tokio::sync::Mutex<i64>>>>,
    /// Held while Piggy gets an image ready for a network. A large photo needs a lot of memory for that.
    pub drawing: Arc<tokio::sync::Mutex<()>>,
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
    Direct(direct::Login),
}

impl Services {
    pub fn new(options: Options, db: Db) -> Self {
        Self {
            http: Http::default(),
            options,
            limited_until: Mutex::default(),
            db,
            renewing: Mutex::default(),
            drawing: Arc::default(),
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
            Login::Direct(login) => Client::Direct(login.client(self)),
        }
    }

    /// Runs something that nobody wants to wait for as long as for a post. The browser gives up before a service that never
    /// answers has used up the usual time, and then it cannot say what is wrong.
    pub async fn hurry<T>(&self, work: impl Future<Output = T>) -> T {
        let hurry = Hurry {
            answer_timeout: self.options.login_answer_timeout,
            deadline: Instant::now() + self.options.login_timeout,
        };
        hurry.scope(work).await
    }

    pub fn lookup_delay(&self) -> i64 {
        self.options.lookup_delay
    }

    pub fn retry_delay(&self) -> i64 {
        self.options.retry_delay
    }

    pub fn notice_delay(&self) -> Duration {
        self.options.notice_delay
    }

    /// A request to the push service of a browser. It uses the same HTTP client, because a second one would need as much
    /// memory again.
    pub async fn request(&self, method: Method, url: Url) -> Result<RequestBuilder, Failure> {
        self.http.without_key(method, url).await
    }

    fn renewing(&self, account: &str) -> Arc<tokio::sync::Mutex<i64>> {
        let mut renewing = lock(&self.renewing);
        renewing.entry(account.to_owned()).or_default().clone()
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
    Direct(Direct<'a>),
}

/// Nobody asks for these: an account is a single channel, see [`Direct::channel`], and its posts are online already.
const NOT_HELD: &str = "Piggy publishes to this channel by itself, so no service has the post.";

impl Client<'_> {
    /// The name of the account and its channels. Shows whether the key works.
    pub async fn account(&self) -> Result<Account, Failure> {
        match self {
            Self::Buffer(buffer) => buffer.account().await,
            Self::Postiz(postiz) => postiz.account().await,
            Self::Direct(_) => Err(Failure::refused(NOT_HELD)),
        }
    }

    /// Where uploaded files belong to: one that was uploaded for a channel works for every channel with
    /// the same owner. `None` if it only works for one post. `key` is that of the delivery.
    pub fn file_owner(&self, channel: &Stored, key: Id) -> Option<String> {
        match self {
            Self::Buffer(_) => Some(channel.organization.clone().unwrap_or_default()),
            Self::Postiz(postiz) => Some(postiz.url.to_string()),
            Self::Direct(direct) => direct.file_owner(channel, key),
        }
    }

    /// The files of an article stay at the network, whether it goes out or not. So `may_go` has the last word there.
    pub async fn upload(
        &self,
        owner: &str,
        file: &File,
        may_go: &MayGo<'_>,
    ) -> Result<RemoteFile, Failure> {
        match self {
            Self::Buffer(buffer) => buffer.upload(owner, file).await,
            Self::Postiz(postiz) => postiz.upload(file).await,
            Self::Direct(direct) => direct.upload(file, may_go).await,
        }
    }

    /// Leaves out the uploaded files that are gone, as far as the service shows its files to the user.
    pub async fn keep_present(&self, files: &mut HashMap<Id, RemoteFile>) -> Result<(), Failure> {
        match self {
            Self::Buffer(_) | Self::Postiz(_) => Ok(()),
            Self::Direct(direct) => direct.keep_present(files).await,
        }
    }

    /// The draft that [`Client::create`] publishes, with everything that is in the submission. `None` if there is no
    /// such step.
    pub async fn draft(
        &self,
        submission: &Submission,
        may_go: &MayGo<'_>,
    ) -> Result<Option<Written>, Failure> {
        match self {
            Self::Buffer(_) | Self::Postiz(_) => Ok(None),
            Self::Direct(direct) => direct.draft(submission, may_go).await,
        }
    }

    pub fn has_drafts(&self) -> bool {
        matches!(self, Self::Direct(direct) if direct.has_drafts())
    }

    /// `may_go` has the last word right before a network gets the next post of a thread. The services get all of it at
    /// once.
    pub async fn create(
        &self,
        submission: &Submission,
        may_go: impl Future<Output = Result<(), Failure>>,
    ) -> Result<Created, Failure> {
        match self {
            Self::Buffer(buffer) => buffer.create(submission).await.map(Created::Held),
            Self::Postiz(postiz) => postiz.create(submission).await.map(Created::Held),
            Self::Direct(direct) => direct.create(submission, may_go).await,
        }
    }

    /// Finds what would go wrong when a part of a post is out already, as far as the network can say that before. It also
    /// does what else can take a while. After that, Piggy looks again whether it may send the post. Returns the id that
    /// the network knows the channel by now, if that is another one.
    pub async fn check(
        &self,
        channel: &Stored,
        segments: &[Segment],
    ) -> Result<Option<String>, Failure> {
        match self {
            Self::Buffer(_) | Self::Postiz(_) => Ok(None),
            Self::Direct(direct) => direct.check(channel, segments).await,
        }
    }

    /// How long a thread waits between two posts.
    pub fn pause(&self) -> Duration {
        match self {
            Self::Buffer(_) | Self::Postiz(_) => Duration::ZERO,
            Self::Direct(direct) => direct.pause(),
        }
    }

    pub async fn delete(&self, id: &str) -> Result<(), Failure> {
        match self {
            Self::Buffer(buffer) => buffer.delete(id).await,
            Self::Postiz(postiz) => postiz.delete(id).await,
            Self::Direct(_) => Err(Failure::refused(NOT_HELD)),
        }
    }

    /// What there is to choose from for the settings of a post. `tool` is one of the channel.
    pub async fn look_up(
        &self,
        channel: &Stored,
        tool: &str,
        data: &Map<String, Value>,
    ) -> Result<Value, Failure> {
        match self {
            Self::Buffer(_) => Err(Failure::refused("Buffer cannot look that up.")),
            Self::Postiz(postiz) => postiz.look_up(&channel.remote_id, tool, data).await,
            Self::Direct(direct) => direct.look_up(tool).await,
        }
    }

    /// What became of posts, in the same order.
    pub async fn statuses(&self, posts: &[Known]) -> Result<Vec<Status>, Failure> {
        match self {
            Self::Buffer(buffer) => buffer.statuses(posts).await,
            Self::Postiz(postiz) => postiz.statuses(posts).await,
            Self::Direct(_) => Err(Failure::refused(NOT_HELD)),
        }
    }

    /// The posts that could be the one that Piggy sent, which is an attempt to publish `post`. A network that takes only
    /// one version of a post can have the one of another attempt instead, which is the `rival`.
    pub async fn look(
        &self,
        channel: &Stored,
        post: Id,
        attempt: &Attempt,
        rival: Option<&Content>,
    ) -> Result<Look, Failure> {
        match self {
            Self::Buffer(buffer) => buffer.candidates(channel, attempt).await.map(Look::Held),
            Self::Postiz(postiz) => postiz.candidates(channel, attempt).await.map(Look::Held),
            Self::Direct(direct) => direct.look(post, attempt, rival).await,
        }
    }
}
