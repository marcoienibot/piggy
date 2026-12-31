//! Requests to the services.

use std::{
    fmt::Display,
    io::{self, SeekFrom},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use axum::body::Bytes;
use futures_util::{Stream, TryStreamExt};
use reqwest::{
    Body, Client, Method, RequestBuilder, StatusCode,
    header::{
        AUTHORIZATION, CONTENT_LENGTH, HeaderMap, HeaderName, HeaderValue, LOCATION, RETRY_AFTER,
    },
    multipart::Part as FormPart,
    redirect, retry,
};
use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    sync::OnceCell,
};
use tokio_util::io::ReaderStream;
use url::Url;

use super::{ApiKey, Cause, Failure, File};
use crate::time::{from_iso, unix_now};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// In bytes. An answer is held in memory.
const MAX_ANSWER: usize = 16 * 1024 * 1024;
/// In seconds, if the service does not say when it takes requests again.
const DEFAULT_WAIT: i64 = 15 * 60;
/// In seconds. The limits of Buffer are for 30 days at most.
pub const LONGEST_WAIT: i64 = 30 * 24 * 60 * 60;
const LIMIT_RESET: HeaderName = HeaderName::from_static("x-ratelimit-reset");
/// In bytes per second. An upload that is slower than this is given up.
const SLOWEST_UPLOAD: u64 = 50 * 1024;
/// In characters, for an error of a service.
const MAX_REASON: usize = 500;
pub const NO_TYPE: &str = "An image or video of this post has no valid type.";

tokio::task_local! {
    static HURRY: Hurry;
}

/// Limits for the time of requests that replace their own ones. See [`Services::hurry`](super::Services::hurry).
#[derive(Clone, Copy)]
pub struct Hurry {
    /// How long each answer can take.
    pub answer_timeout: Duration,
    /// When the last one has to be there.
    pub deadline: Instant,
}

impl Hurry {
    pub async fn scope<T>(self, work: impl Future<Output = T>) -> T {
        HURRY.scope(self, work).await
    }

    fn timeout(&self) -> Duration {
        let left = self.deadline.saturating_duration_since(Instant::now());
        self.answer_timeout.min(left)
    }
}

/// Whether requests have less time than usual at the moment.
pub fn is_hurried() -> bool {
    HURRY.try_with(|_| ()).is_ok()
}

#[derive(Default)]
pub struct Http(OnceCell<Client>);

/// What a server answered.
pub struct Answer {
    /// Where the request went.
    address: Url,
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: String,
}

impl Http {
    /// A request with the key in its header, after `prefix`.
    pub async fn request(
        &self,
        method: Method,
        url: Url,
        prefix: &str,
        key: &ApiKey,
    ) -> Result<RequestBuilder, Failure> {
        let mut key = HeaderValue::try_from(format!("{prefix}{}", key.0))
            .map_err(|_| Failure::refused("This is not an API key or access token."))?;
        key.set_sensitive(true);
        let request = self.without_key(method, url).await?;
        Ok(request.header(AUTHORIZATION, key))
    }

    /// For a service that takes the key somewhere else, or needs none.
    pub async fn without_key(&self, method: Method, url: Url) -> Result<RequestBuilder, Failure> {
        let client = self.0.get_or_try_init(async || client()).await;
        let client = client.map_err(|error| {
            tracing::error!("cannot create the HTTP client: {error}");
            Failure::refused(
                "Piggy cannot connect to other servers. The server log has the details.",
            )
        })?;
        Ok(client.request(method, url))
    }
}

/// Built for the first request, so that a Piggy without a service does not need the memory.
fn client() -> reqwest::Result<Client> {
    Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        // A redirect could send the key to another server.
        .redirect(redirect::Policy::none())
        // A connection that the service has closed in the meantime would make it unclear whether a post
        // arrived. The same goes for a second try that nobody asked for.
        .pool_max_idle_per_host(0)
        .retry(retry::never())
        .http1_only()
        .user_agent(concat!("Piggy/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// Sends a request and reads the answer. `service` and `secret` are the names of the service and its key for the user.
/// `keys` is everything in the request that nobody may see.
pub async fn send(
    service: impl Display + Copy,
    secret: &str,
    keys: &[&ApiKey],
    request: RequestBuilder,
) -> Result<Answer, Failure> {
    let answer = exchange(service, keys, request).await?;
    judge(service, secret, answer)
}

/// What the status of an answer means everywhere.
pub fn judge(
    service: impl Display + Copy,
    secret: &str,
    answer: Answer,
) -> Result<Answer, Failure> {
    let (status, headers) = (answer.status, &answer.headers);
    if status == StatusCode::UNAUTHORIZED {
        return Err(Failure::unauthorized(service, secret));
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Err(Failure::limited(service, unix_now() + wait(headers)));
    }
    if status.is_redirection() {
        return Err(redirected(service, secret, &answer.address, headers));
    }
    match answer.trouble(service) {
        Some(failure) => Err(failure),
        None => Ok(answer),
    }
}

/// Sends a request to a service that says in the answer itself what became of it. So this takes every answer.
pub async fn exchange(
    service: impl Display + Copy,
    keys: &[&ApiKey],
    request: RequestBuilder,
) -> Result<Answer, Failure> {
    let lost = |error: reqwest::Error| lost(service, &error);
    let request = match HURRY.try_with(Hurry::timeout) {
        Ok(timeout) => request.timeout(timeout),
        Err(_) => request,
    };
    let mut response = request.send().await.map_err(lost)?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(lost)? {
        if body.len() + chunk.len() > MAX_ANSWER {
            return Err(Failure::unclear(format!(
                "The answer of {service} is too long."
            )));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Answer {
        address: response.url().clone(),
        status: response.status(),
        headers: response.headers().clone(),
        body: without(keys, &String::from_utf8_lossy(&body)),
    })
}

/// Nothing that a service says about a key can end up in an error or a log. JSON can have it in another form, such as
/// with `\u003a` for a colon.
pub fn without(keys: &[&ApiKey], body: &str) -> String {
    let hide = |text: &str| {
        let text = text.to_owned();
        keys.iter()
            .fold(text, |text, key| text.replace(&key.0, "…"))
    };
    let json = Some(body).filter(|body| body.contains('\\'));
    match json.and_then(|body| serde_json::from_str(body).ok()) {
        Some(json) => map_texts(json, &hide).to_string(),
        None => hide(body),
    }
}

fn map_texts(json: Value, change: &impl Fn(&str) -> String) -> Value {
    match json {
        Value::String(text) => change(&text).into(),
        Value::Array(items) => items
            .into_iter()
            .map(|one| map_texts(one, change))
            .collect(),
        Value::Object(fields) => fields
            .into_iter()
            .map(|(name, value)| (change(&name), map_texts(value, change)))
            .collect(),
        other => other,
    }
}

fn redirected(service: impl Display, secret: &str, from: &Url, headers: &HeaderMap) -> Failure {
    let to = headers.get(LOCATION).and_then(|to| to.to_str().ok());
    let to = to.and_then(|to| Some(from.join(to).ok()?.origin()));
    let Some(to) = to.filter(|to| *to != from.origin()) else {
        return Failure::refused(format!("There is no {service} at this address."));
    };
    let to = to.ascii_serialization();
    Failure::refused(format!(
        "The address of {service} leads to {to}. Piggy does not send the {secret} there. If that is the right address, enter it instead."
    ))
}

fn lost(service: impl Display, error: &reqwest::Error) -> Failure {
    if error.is_connect() {
        let message = format!("{service} cannot be reached at the moment.");
        Failure::new(Cause::Unreachable, message)
    } else if error.is_builder() {
        Failure::refused(format!("The address of {service} does not work."))
    } else if error.is_timeout() {
        Failure::unclear(format!("{service} did not answer in time."))
    } else {
        Failure::unclear(format!("The connection to {service} was interrupted."))
    }
}

/// Reads an address that a person wrote.
pub fn parse_address(address: &str) -> Option<Url> {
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

/// Streams a part of a file as the body, so that it is never in memory as a whole.
pub async fn with_file(
    request: RequestBuilder,
    file: &File,
    offset: u64,
    length: u64,
) -> Result<RequestBuilder, Failure> {
    let body = read(file, offset, length).await?;
    Ok(request.header(CONTENT_LENGTH, length).body(body))
}

pub async fn read(file: &File, offset: u64, length: u64) -> Result<Body, Failure> {
    stream(file, offset, length).await.map(Body::wrap_stream)
}

/// Streams a whole file as the body. `change` gets each part of it, and where that starts.
pub async fn with_changed_file(
    request: RequestBuilder,
    file: &File,
    change: impl Fn(u64, &mut [u8]) + Send + 'static,
) -> Result<RequestBuilder, Failure> {
    let body = read_changed(file, change).await?;
    Ok(request.header(CONTENT_LENGTH, file.size).body(body))
}

pub async fn read_changed(
    file: &File,
    change: impl Fn(u64, &mut [u8]) + Send + 'static,
) -> Result<Body, Failure> {
    let mut at = 0;
    let bytes = stream(file, 0, file.size).await?;
    let bytes = bytes.map_ok(move |part| {
        let mut part = Vec::from(part);
        change(at, &mut part);
        at += part.len() as u64;
        part
    });
    Ok(Body::wrap_stream(bytes))
}

async fn stream(
    file: &File,
    offset: u64,
    length: u64,
) -> Result<impl Stream<Item = io::Result<Bytes>> + Send + 'static, Failure> {
    let open = async || {
        let mut open = tokio::fs::File::open(&file.path).await?;
        open.seek(SeekFrom::Start(offset)).await?;
        io::Result::Ok(open)
    };
    let open = open().await.map_err(|error| unreadable(file, &error))?;
    Ok(ReaderStream::new(open.take(length)))
}

pub fn unreadable(file: &File, error: &io::Error) -> Failure {
    tracing::error!("cannot read {}: {error}", file.path.display());
    Failure::refused("An image or video of this post cannot be read on the server.")
}

/// How long it may take to send this many bytes.
pub fn upload_time(bytes: u64) -> Duration {
    Duration::from_secs(bytes / SLOWEST_UPLOAD)
}

/// How long an upload of this size and its answer may take, if nobody wants the post any more when no time is `left`.
pub fn time_for(size: u64, left: Duration, answer: Duration) -> Duration {
    left.min(answer + upload_time(size))
}

/// How many bytes of the files that go along with a post were not read yet. As long as there are some, the network cannot
/// have the whole request, and it does nothing before that.
#[derive(Default)]
pub struct Unread(Arc<AtomicU64>);

impl Unread {
    /// The file as a part of a form.
    pub async fn part(&self, file: &File) -> Result<FormPart, Failure> {
        self.0.fetch_add(file.size, Ordering::Relaxed);
        let unread = self.0.clone();
        let bytes = stream(file, 0, file.size).await?.inspect_ok(move |bytes| {
            unread.fetch_sub(bytes.len() as u64, Ordering::Relaxed);
        });
        let part = FormPart::stream_with_length(Body::wrap_stream(bytes), file.size);
        part.file_name(file.name.clone())
            .mime_str(&file.mime)
            .map_err(|_| Failure::refused(NO_TYPE))
    }

    /// What it means for the post that the request failed.
    pub fn explain(&self, failure: Failure) -> Failure {
        if failure.cause == Cause::Unclear && self.0.load(Ordering::Relaxed) > 0 {
            Failure::new(Cause::Unreachable, failure.message)
        } else {
            failure
        }
    }
}

/// How long to wait, in seconds.
pub fn wait(headers: &HeaderMap) -> i64 {
    let text = |name| headers.get(name)?.to_str().ok();
    let wait = text(RETRY_AFTER).and_then(|wait| wait.trim().parse().ok());
    // Mastodon only says when it is over.
    let end = || text(LIMIT_RESET).and_then(from_iso);
    let wait = wait.or_else(|| end().map(|end| end - unix_now()));
    wait.unwrap_or(DEFAULT_WAIT).clamp(1, LONGEST_WAIT)
}

impl Answer {
    /// What to say if the server has a problem, so that nobody knows what became of the request.
    pub fn trouble(&self, service: impl Display) -> Option<Failure> {
        let status = self.status;
        let is_so = status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT;
        let message = || format!("{service} has a problem at the moment ({status}).");
        is_so.then(|| Failure::unclear(message()))
    }

    /// The answer as JSON. Nobody knows what happened if it is something else.
    pub fn json(&self, service: impl Display) -> Result<Value, Failure> {
        serde_json::from_str(&self.body)
            .map_err(|_| Failure::unclear(format!("{service} gave an answer that makes no sense.")))
    }

    /// What the service says about an error, if it does.
    pub fn reason(&self) -> Option<String> {
        let body: Value = serde_json::from_str(&self.body).ok()?;
        let reason = ["message", "msg", "error"].iter().find_map(|key| {
            let reason = body.get(key)?;
            match reason {
                Value::String(text) => Some(text.clone()),
                Value::Array(texts) => {
                    let texts: Vec<&str> = texts.iter().filter_map(Value::as_str).collect();
                    (!texts.is_empty()).then(|| texts.join(" "))
                }
                _ => None,
            }
        });
        reason.map(|reason| shorten(&reason))
    }
}

/// Services can put a whole stack trace in an error.
pub fn shorten(text: &str) -> String {
    let text = text.trim();
    match text.char_indices().nth(MAX_REASON) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_reason_of_an_error_is_read() {
        let reason = |body: &str| {
            let answer = Answer {
                address: "https://a.example".parse().unwrap(),
                status: StatusCode::BAD_REQUEST,
                headers: HeaderMap::new(),
                body: body.into(),
            };
            answer.reason()
        };
        let text = |text: &str| Some(text.to_owned());
        assert_eq!(reason(r#"{"error":"No"}"#), text("No"));
        assert_eq!(reason(r#"{"message":["No","Never"]}"#), text("No Never"));
        // Mastodon can describe other things with this.
        assert_eq!(reason(r#"{"description":"No"}"#), None);
        assert_eq!(reason("No"), None);
    }

    #[test]
    fn an_upload_ends_when_nobody_wants_the_post_any_more() {
        let [answer, short, hour] = [60, 100, 3_600].map(Duration::from_secs);
        assert_eq!(time_for(0, hour, answer), answer);
        assert_eq!(time_for(50 * 1024 * 40, hour, answer), short);
        // Ten large videos.
        assert_eq!(time_for(500 * 1024 * 1024, hour, answer), hour);
        assert_eq!(time_for(500 * 1024 * 1024, short, answer), short);
        // Not even the answer gets more time.
        let second = Duration::from_secs(1);
        assert_eq!(time_for(1, second, answer), second);
    }

    #[test]
    fn a_key_is_removed_in_every_form() {
        let keys = [&ApiKey("1:a/b".into()), &ApiKey("token".into())];
        for (body, expected) in [
            (r#"The key 1:a/b is wrong"#, "The key … is wrong"),
            (r#"{"error":"1:a/b"}"#, r#"{"error":"…"}"#),
            (
                r#"{"\u0031:a/b":[{"error":"No \"1\u003aa\/b\"","code":4}]}"#,
                r#"{"…":[{"code":4,"error":"No \"…\""}]}"#,
            ),
            (
                r#"{"error":"tok\u0065n 1:a/b token"}"#,
                r#"{"error":"… … …"}"#,
            ),
            // This is no JSON.
            (r#"\ 1:a/b"#, r#"\ …"#),
        ] {
            assert_eq!(without(&keys, body), expected);
        }
    }
}
