//! A server that behaves like Buffer, Postiz, Mastodon, Bluesky, Telegram, Discord, Dev.to and WordPress, as their docs
//! and answers describe it. Tests can make it fail in every way that matters.

use std::{
    collections::HashMap,
    future::pending,
    io,
    panic::resume_unwind,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{Query, State},
    http::{HeaderMap, Method, Response, StatusCode, Uri},
    response::{IntoResponse, Redirect},
};
use futures_util::stream;
use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::oneshot, time::timeout};
use url::Url;

use super::{
    bluesky::{Bluesky, REPLIES},
    devto::Devto,
    discord::Discord,
    mastodon::Mastodon,
    telegram::Telegram,
    wordpress::WordPress,
};
use crate::{
    auth::lock,
    services,
    time::{from_iso, to_iso, unix_now},
};

/// How many posts Buffer lists at once.
pub const PAGE: usize = 100;
pub const KEY: &str = "key-that-nobody-may-see";
/// Another key of the same account.
pub const NEW_KEY: &str = "new-key-that-nobody-may-see";

pub struct Fake {
    pub url: Url,
    service: Arc<Mutex<Service>>,
}

/// What happens to a request instead of what it asks for.
#[derive(Debug)]
pub enum Reaction {
    /// Only this answer.
    Answer(u16, &'static [(&'static str, &'static str)], Value),
    /// Only this, which does not have to be JSON.
    Raw(u16, String),
    /// It works, but its answer gets lost on the way.
    Lost,
    /// It works, but Piggy never gets an answer.
    Silent,
    /// The connection ends in the middle of the request. Only for Telegram and Discord, which do nothing before they have
    /// all of it.
    Cut,
    /// Something happens once the test says so: `None` if it just works then.
    Wait(oneshot::Receiver<Option<Reaction>>),
}

/// Nothing special, for a request before the one that something happens to.
pub fn works() -> Reaction {
    let (go_on, ready) = oneshot::channel();
    go_on.send(None).unwrap();
    Reaction::Wait(ready)
}

#[derive(Clone, Debug)]
pub struct Received {
    /// Such as `CreatePost` or `POST /upload`.
    pub name: String,
    pub headers: HeaderMap,
    /// `Null` if it is not JSON.
    pub json: Value,
    pub body: Bytes,
}

/// A post at the service.
#[derive(Clone, Debug)]
pub struct Post {
    pub id: String,
    pub channel: String,
    pub text: String,
    pub due_at: i64,
    pub created_at: i64,
    pub is_now: bool,
    /// What the service calls it.
    pub status: String,
    /// What Postiz says about it, if the status is `ERROR`.
    pub error: Option<String>,
    /// Where it is online, if the status does not say so already.
    pub link: Option<String>,
}

impl Post {
    /// Created just now. Without a time, it goes out now too.
    pub fn new(id: &str, channel: &str, text: &str, due_at: Option<i64>, status: &str) -> Self {
        Self {
            id: id.into(),
            channel: channel.into(),
            text: text.into(),
            due_at: due_at.unwrap_or_else(unix_now),
            created_at: unix_now(),
            is_now: due_at.is_none(),
            status: status.into(),
            error: None,
            link: None,
        }
    }
}

/// Everything about it that tests can change.
#[derive(Default)]
pub struct Service {
    pub requests: Vec<Received>,
    /// The next request whose name starts with this gets the reaction.
    pub reactions: Vec<(&'static str, Reaction)>,
    /// What Buffer or Postiz lists.
    pub channels: Vec<Value>,
    pub posts: Vec<Post>,
    /// What was uploaded, by the id that it got.
    pub files: HashMap<String, Vec<u8>>,
    pub mastodon: Mastodon,
    pub bluesky: Bluesky,
    pub telegram: Telegram,
    pub discord: Discord,
    pub devto: Devto,
    pub wordpress: WordPress,
}

impl Fake {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let service = Arc::new(Mutex::new(Service {
            channels: vec![
                buffer_channel("x1", "twitter"),
                buffer_channel("l1", "linkedin"),
                buffer_channel("m1", "mastodon"),
            ],
            ..Service::default()
        }));
        let router = Router::new().fallback(answer).with_state(service.clone());
        tokio::spawn(async move { axum::serve(listener, router).await });
        Self {
            url: url.parse().unwrap(),
            service,
        }
    }

    pub fn options(&self) -> services::Options {
        services::Options {
            buffer_api: self.url.clone(),
            buffer_uploads: self.url.clone(),
            bluesky_api: self.url.clone(),
            bluesky_directory: self.url.clone(),
            bluesky_video: self.url.clone(),
            telegram_api: self.url.clone(),
            discord_api: self.url.join("/api/v10").unwrap(),
            devto_api: self.url.clone(),
            ..super::services()
        }
    }

    pub fn service(&self) -> MutexGuard<'_, Service> {
        lock(&self.service)
    }

    /// Lets the next request with this name fail.
    pub fn next(&self, name: &'static str, reaction: Reaction) {
        self.service().reactions.push((name, reaction));
    }

    /// The requests since the last call, by name.
    pub fn take(&self) -> Vec<String> {
        let requests = std::mem::take(&mut self.service().requests);
        requests.into_iter().map(|request| request.name).collect()
    }

    pub fn count(&self, name: &str) -> usize {
        let service = self.service();
        let requests = service.requests.iter();
        requests
            .filter(|request| request.name.starts_with(name))
            .count()
    }

    /// Waits for a request with this name.
    pub async fn until(&self, name: &str) {
        let request = async {
            while self.count(name) == 0 {
                tokio::task::yield_now().await;
            }
        };
        timeout(Duration::from_secs(10), request).await.expect(name);
    }

    /// The JSON of the last request with this name.
    pub fn last(&self, name: &str) -> Value {
        let service = self.service();
        let mut requests = service.requests.iter().rev();
        let request = requests.find(|request| request.name.starts_with(name));
        request.expect(name).json.clone()
    }

    pub fn texts(&self) -> Vec<String> {
        let service = self.service();
        service.posts.iter().map(|post| post.text.clone()).collect()
    }

    pub fn set_status(&self, status: &str) {
        for post in &mut self.service().posts {
            post.status = status.into();
        }
    }
}

pub fn buffer_channel(id: &str, service: &str) -> Value {
    json!({
        "id": id, "name": format!("@{service}"), "displayName": null, "service": service, "type": "profile",
        "isDisconnected": false, "isLocked": false, "isQueuePaused": false, "hasActiveMemberDevice": true,
        "metadata": {},
    })
}

pub fn postiz_channel(id: &str, identifier: &str) -> Value {
    json!({
        "id": id, "name": identifier, "identifier": identifier, "picture": "", "disabled": false,
        "refreshNeeded": false, "profile": format!("@{identifier}"),
    })
}

pub fn json_answer(status: u16, json: &Value) -> Response<Body> {
    Response::builder()
        .status(status)
        .body(Body::from(json.to_string()))
        .unwrap()
}

/// A file in a form.
#[derive(Clone, Debug, PartialEq)]
pub struct FormFile {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl FormFile {
    /// The first part of a form.
    pub fn read(body: &[u8]) -> Self {
        let find = |bytes: &[u8], end: &[u8]| {
            let mut places = bytes.windows(end.len());
            places.position(|place| place == end).unwrap()
        };
        let boundary = &body[..find(body, b"\r\n")];
        let head_length = find(body, b"\r\n\r\n");
        let head = str::from_utf8(&body[..head_length]).unwrap();
        let content = &body[head_length + 4..];
        let end = find(content, &[b"\r\n", boundary].concat());
        let after = |name: &str| {
            let (_, rest) = head.split_once(name).unwrap();
            rest.split(['"', '\r']).next().unwrap().to_owned()
        };
        Self {
            name: after("filename=\""),
            mime: after("Content-Type: "),
            bytes: content[..end].to_vec(),
        }
    }
}

async fn answer(
    State(service): State<Arc<Mutex<Service>>>,
    Query(query): Query<HashMap<String, String>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response<Body> {
    let discord = uri.path().strip_prefix("/api/v10");
    let path = uri.path().trim_start_matches("/api/public/v1");
    let path = discord.unwrap_or(path);
    // The token is a part of the path.
    let bot = path
        .strip_prefix("/bot")
        .and_then(|bot| bot.split_once('/'));
    let known_name = match bot {
        Some((_, action)) => Some(format!("{method} {action}")),
        None => discord.map(|path| format!("{method} {path}")),
    };
    if let Some(name) = known_name.clone() {
        let mut service = lock(&service);
        let mut reactions = service.reactions.iter();
        let is_cut = |(expected, reaction): &(&str, Reaction)| {
            *expected == name && matches!(reaction, Reaction::Cut)
        };
        if let Some(index) = reactions.position(is_cut) {
            service.reactions.remove(index);
            service.requests.push(Received {
                name,
                headers,
                json: Value::Null,
                body: Bytes::new(),
            });
            drop(service);
            // Ends the task of the connection, without a message.
            resume_unwind(Box::new("cut"));
        }
    }
    let body = to_bytes(body, usize::MAX).await.unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap_or_default();
    // Such as `mutation CreatePost($input …`.
    let operation = json["query"].as_str().and_then(|query| {
        let name = query.split_whitespace().nth(1)?;
        name.split('(').next()
    });
    // WordPress has two addresses for everything, and here they have the same name.
    let route = match path {
        "/index.php" => query.get("rest_route").map(String::as_str),
        path => path.strip_prefix("/wp-json"),
    };
    let path = route.unwrap_or(path);
    let mut name = known_name
        .or(operation.map(Into::into))
        .unwrap_or_else(|| format!("{method} {path}"));
    // Piggy asks for records of two kinds before and after a post, and tests have to tell them apart.
    if query.get("collection").is_some_and(|name| name == REPLIES) {
        name = format!("{method} {REPLIES}");
    }
    let mut reaction = {
        let mut service = lock(&service);
        service.requests.push(Received {
            name: name.clone(),
            headers: headers.clone(),
            json: json.clone(),
            body: body.clone(),
        });
        let mut reactions = service.reactions.iter();
        let next = reactions.position(|(expected, _)| name.starts_with(expected));
        next.map(|index| service.reactions.remove(index).1)
    };
    if let Some(Reaction::Wait(ready)) = reaction {
        reaction = ready.await.unwrap();
    }
    if let Some(Reaction::Answer(status, headers, json)) = reaction {
        let mut answer = json_answer(status, &json);
        for (name, value) in headers {
            answer.headers_mut().insert(*name, value.parse().unwrap());
        }
        return answer;
    }
    if let Some(Reaction::Raw(status, body)) = reaction {
        let answer = Response::builder().status(status);
        return answer.body(Body::from(body)).unwrap();
    }
    if path.starts_with("/push/") {
        // The push service of a browser takes every message.
        return StatusCode::CREATED.into_response();
    }
    if route.is_some() && lock(&service).wordpress.is_plain == uri.path().starts_with("/wp-json") {
        // The web server does not know the page.
        return StatusCode::NOT_FOUND.into_response();
    }
    let authorization = headers
        .get("authorization")
        .and_then(|key| key.to_str().ok());
    let is_mastodon = ["/api/v1/", "/api/v2/"]
        .iter()
        .any(|api| path.starts_with(api));
    let is_bluesky = path.starts_with("/xrpc/") || path.starts_with("/did:");
    let is_devto = ["/api/users", "/api/articles", "/api/images"]
        .iter()
        .any(|api| path.starts_with(api));
    let is_postiz = uri.path().starts_with("/api/public/v1/");
    let is_bot = bot.is_some() || discord.is_some();
    let is_network = is_mastodon || is_bluesky || is_bot || is_devto || route.is_some();
    if !is_postiz && !is_network && operation.is_none() && !path.starts_with("/uploads") {
        // The web app of Postiz.
        return Redirect::temporary("/auth").into_response();
    }
    let key = match authorization {
        Some(key) if is_postiz => Some(key),
        other => other.and_then(|header| header.strip_prefix("Bearer ")),
    };
    if !is_network && !matches!(key, Some(KEY | NEW_KEY)) {
        return json_answer(401, &json!({ "errors": [{ "message": "Unauthorized" }] }));
    }
    let answer = {
        let mut service = lock(&service);
        if let Some((token, action)) = bot {
            service.telegram.answer(token, action, &headers, &body)
        } else if discord.is_some() {
            service
                .discord
                .answer(&method, path, &query, &headers, &body)
        } else if is_postiz {
            service.postiz(&method, path, &query, &json)
        } else if is_mastodon {
            let mastodon = &mut service.mastodon;
            mastodon.answer(key, &method, path, &query, &headers, &body)
        } else if is_bluesky {
            let bluesky = &mut service.bluesky;
            bluesky.answer(key, &method, path, &query, &headers, &body)
        } else if is_devto {
            service.devto.answer(&method, path, &query, &headers, &body)
        } else if route.is_some() {
            service
                .wordpress
                .answer(&method, path, &query, &headers, &body)
        } else if let Some(name) = operation {
            json_answer(200, &service.buffer(name, &json))
        } else {
            service.tus(&method, path, &headers, &body)
        }
    };
    if matches!(reaction, Some(Reaction::Silent)) {
        pending::<()>().await;
    }
    if matches!(reaction, Some(Reaction::Lost)) {
        // Ends the connection in the middle of the answer.
        let broken = stream::iter([Err::<Bytes, _>(io::Error::other("lost"))]);
        return Response::new(Body::from_stream(broken));
    }
    answer
}

impl Service {
    fn create(
        &mut self,
        channel: &Value,
        text: &Value,
        due_at: Option<i64>,
        status: &str,
    ) -> String {
        let id = format!("post-{}", self.posts.len() + 1);
        let (channel, text) = (channel.as_str().unwrap(), text.as_str().unwrap());
        self.posts
            .push(Post::new(&id, channel, text, due_at, status));
        id
    }

    fn store(&mut self, bytes: Vec<u8>) -> String {
        let id = format!("file-{}", self.files.len() + 1);
        self.files.insert(id.clone(), bytes);
        id
    }

    fn buffer(&mut self, operation: &str, request: &Value) -> Value {
        let variables = &request["variables"];
        let id = variables["id"].as_str().unwrap_or_default();
        match operation {
            "Account" => json!({ "data": { "account": { "organizations": [
                { "id": "org", "name": "Bakery", "limits": { "scheduledPosts": 10 } },
            ] } } }),
            "Channels" => {
                let scheduled = self.posts.iter().filter(|post| post.status == "scheduled");
                let scheduled =
                    scheduled.map(|post| json!({ "node": { "channelId": post.channel } }));
                json!({ "data": {
                    "channels": self.channels,
                    "scheduled": {
                        "edges": scheduled.collect::<Vec<_>>(),
                        "pageInfo": { "hasNextPage": false },
                    },
                } })
            }
            "CreatePost" => {
                let input = &variables["input"];
                let assets = input["assets"].as_array().unwrap().iter();
                let mut ids = assets.map(|asset| match asset.get("image") {
                    Some(image) => image["id"].as_str().unwrap(),
                    None => asset["video"]["id"].as_str().unwrap(),
                });
                if !ids.all(|id| self.files.contains_key(id)) {
                    return json!({ "data": { "createPost": {
                        "__typename": "InvalidInputError", "message": "Asset not found",
                    } } });
                }
                let due_at = input["dueAt"].as_str().and_then(from_iso);
                let status = if due_at.is_some() {
                    "scheduled"
                } else {
                    "sending"
                };
                let id = self.create(&input["channelId"], &input["text"], due_at, status);
                json!({ "data": { "createPost": { "__typename": "PostActionSuccess", "post": { "id": id } } } })
            }
            "DeletePost" => {
                let before = self.posts.len();
                self.posts.retain(|post| post.id != id);
                let answer = if self.posts.len() < before {
                    json!({ "__typename": "DeletePostSuccess", "id": id })
                } else {
                    json!({ "__typename": "VoidMutationError", "message": "Post not found" })
                };
                json!({ "data": { "deletePost": answer } })
            }
            "CreatedPosts" => {
                let since = from_iso(variables["since"].as_str().unwrap()).unwrap();
                let mut posts: Vec<&Post> = self.posts.iter().collect();
                posts.retain(|p| p.created_at >= since && variables["channel"] == p.channel);
                posts.sort_by_key(|post| post.created_at);
                if !request["query"]
                    .as_str()
                    .unwrap()
                    .contains("direction: asc")
                {
                    posts.reverse();
                }
                let has_more = posts.len() > PAGE;
                let posts = posts.into_iter().take(PAGE);
                let posts = posts.map(|post| {
                    json!({ "node": {
                    "id": post.id, "text": post.text, "dueAt": to_iso(post.due_at),
                    "createdAt": to_iso(post.created_at), "sharedNow": post.is_now, "via": "api",
                } })
                });
                json!({ "data": { "posts": {
                    "edges": posts.collect::<Vec<_>>(), "pageInfo": { "hasNextPage": has_more },
                } } })
            }
            "Statuses" => {
                let mut data = json!({});
                let mut errors = Vec::new();
                for (name, id) in variables.as_object().unwrap() {
                    let post = self.posts.iter().find(|post| *id == post.id);
                    let Some(post) = post else {
                        errors.push(json!({
                            "message": "Post not found", "path": [name], "extensions": { "code": "NOT_FOUND" },
                        }));
                        continue;
                    };
                    let is_sent = post.status == "sent";
                    data[name] = json!({
                        "status": post.status, "dueAt": to_iso(post.due_at),
                        "sentAt": is_sent.then(|| to_iso(post.due_at + 1)),
                        "externalLink": is_sent.then(|| format!("https://example.com/{}", post.id)),
                        "error": (post.status == "error").then(|| json!({ "message": "Duplicate post" })),
                    });
                }
                if errors.is_empty() {
                    json!({ "data": data })
                } else {
                    json!({ "data": null, "errors": errors })
                }
            }
            other => panic!("{other}"),
        }
    }

    /// The upload server of Buffer.
    fn tus(
        &mut self,
        method: &Method,
        path: &str,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Response<Body> {
        assert_eq!(headers["tus-resumable"], "1.0.0");
        let size = |name: &str| {
            headers
                .get(name)
                .map(|n| n.to_str().unwrap().parse().unwrap())
        };
        let id = if *method == Method::POST {
            self.store(Vec::new())
        } else {
            path.trim_start_matches("/uploads/").to_owned()
        };
        let total: usize = size("upload-length").unwrap_or(super::media::MOVIE);
        let file = self.files.get_mut(&id).unwrap();
        if *method == Method::PATCH {
            assert_eq!(size("upload-offset"), Some(file.len()));
        }
        file.extend_from_slice(body);
        if file.len() == total {
            return json_answer(201, &json!({ "id": id, "status": "ready" }));
        }
        Response::builder()
            .status(if *method == Method::POST {
                StatusCode::CREATED
            } else {
                StatusCode::NO_CONTENT
            })
            .header("location", format!("/uploads/{id}"))
            .header("upload-offset", file.len())
            .body(Body::empty())
            .unwrap()
    }

    fn postiz(
        &mut self,
        method: &Method,
        path: &str,
        query: &HashMap<String, String>,
        json: &Value,
    ) -> Response<Body> {
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let answer = match (method.as_str(), &parts[..]) {
            ("GET", ["is-connected"]) => json!({ "connected": true }),
            ("GET", ["me"]) => json!({ "organization": { "name": "Bakery" } }),
            ("GET", ["integrations"]) => json!(self.channels),
            ("GET", ["integration-settings", _]) => json!({ "output": {
                "rules": "", "maxLength": 300,
                "settings": { "type": "object", "properties": {} },
                "tools": [{
                    "methodName": "flairs", "description": "Lists flairs",
                    "dataSchema": [{ "key": "subreddit", "type": "string", "description": "Its name" }],
                }],
            } }),
            ("POST", ["integration-trigger", _]) => json!({ "output": json["data"] }),
            ("POST", ["upload"]) => {
                let id = self.store(Vec::new());
                json!({ "id": id, "path": format!("https://postiz.example.com/{id}.png") })
            }
            ("POST", ["posts"]) => {
                let post = &json["posts"][0];
                let due_at = from_iso(json["date"].as_str().unwrap());
                let due_at = due_at.filter(|_| json["type"] == "schedule");
                let channel = &post["integration"]["id"];
                let id = self.create(channel, &post["value"][0]["content"], due_at, "QUEUE");
                json!([{ "postId": id, "integration": channel }])
            }
            ("GET", ["posts"]) => {
                let time = |name: &str| from_iso(&query[name]).unwrap();
                let range = time("startDate")..=time("endDate");
                let posts = self
                    .posts
                    .iter()
                    .filter(|post| range.contains(&post.due_at));
                let posts = posts.map(|post| {
                    let is_online = post.status == "PUBLISHED";
                    let link = is_online.then(|| format!("https://example.com/{}", post.id));
                    json!({
                        "id": post.id, "content": post.text, "publishDate": to_iso(post.due_at),
                        "releaseURL": post.link.clone().or(link), "state": post.status,
                        "error": post.error, "integration": { "id": post.channel },
                    })
                });
                json!({ "posts": posts.collect::<Vec<_>>() })
            }
            ("DELETE", ["posts", id]) => {
                self.posts.retain(|post| post.id != *id);
                json!({ "id": id })
            }
            _ => return json_answer(404, &json!({ "message": "Cannot find this" })),
        };
        json_answer(200, &answer)
    }
}
