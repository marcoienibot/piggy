//! Tests of the HTTP interface, through the real router.

mod accounts;
mod agents;
mod ai;
mod articles;
mod backups;
mod bluesky;
mod bluesky_posts;
mod bots;
mod channels;
mod connections;
mod devto;
mod direct;
mod discord;
mod discord_posts;
mod fake;
mod groups;
mod manual;
mod mastodon;
mod media;
mod notifications;
mod people;
mod posting_times;
mod publishing;
mod rescheduling;
mod sync;
mod telegram;
mod unclear;
mod wordpress;

use std::{
    io::{self, Read, Write},
    net::TcpStream,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    http::{Method, Request, Response, StatusCode, header},
};
use futures_util::{FutureExt, StreamExt, stream};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{net::TcpListener, sync::oneshot};
use tower::ServiceExt;
use url::Url;

use self::sync::Browser;
use crate::{ai::Options, auth::SESSION_LIFETIME, cleanup, http, http::App, serve, services};

const ORIGIN: &str = "http://localhost:4747";
const PASSWORD: &str = "correct horse battery";
const NEW_PASSWORD: &str = "a new horse battery";
/// How long an AI run may take.
const MAX_RUN: Duration = Duration::from_secs(5);

/// Services that nobody can reach. No test talks to the real ones.
pub fn services() -> services::Options {
    let nowhere: Url = "http://127.0.0.1:1".parse().unwrap();
    services::Options {
        buffer_api: nowhere.clone(),
        buffer_uploads: nowhere.clone(),
        bluesky_api: nowhere.clone(),
        bluesky_directory: nowhere.clone(),
        bluesky_video: nowhere.clone(),
        telegram_api: nowhere.clone(),
        discord_api: nowhere.clone(),
        devto_api: nowhere,
        answer_timeout: Duration::from_secs(10),
        login_answer_timeout: Duration::from_secs(10),
        login_timeout: Duration::from_secs(10),
        upload_part: 48,
        upload_retry: Duration::ZERO,
        devto_pause: Duration::ZERO,
        lookup_delay: 0,
        retry_delay: 1,
        message_pause: Duration::ZERO,
        notice_delay: Duration::ZERO,
    }
}

struct Server {
    app: Arc<App>,
    router: Router,
    data_dir: TempDir,
}

impl Server {
    fn new() -> Self {
        Self::with_public_url(ORIGIN)
    }

    fn with_public_url(public_url: &str) -> Self {
        Self::open(
            tempfile::tempdir().unwrap(),
            public_url,
            services(),
            MAX_RUN,
        )
    }

    fn with_services(services: services::Options) -> Self {
        Self::open(tempfile::tempdir().unwrap(), ORIGIN, services, MAX_RUN)
    }

    fn open(
        data_dir: TempDir,
        public_url: &str,
        services: services::Options,
        max_run: Duration,
    ) -> Self {
        let public_url = public_url.parse().unwrap();
        // Missing, unless a test creates them. The tests must never start the real programs.
        let ai = Options {
            claude_path: Some(data_dir.path().join("claude")),
            codex_path: Some(data_dir.path().join("codex")),
            max_run,
        };
        let app = App::new(&data_dir.path().join("data"), public_url, services, ai).unwrap();
        Self {
            router: http::router(app.clone()),
            app,
            data_dir,
        }
    }

    /// Stops the server and starts it again with the same data.
    fn restart(self) -> Self {
        self.restart_with(services())
    }

    fn restart_with(self, services: services::Options) -> Self {
        Self::open(self.data_dir, ORIGIN, services, MAX_RUN)
    }

    /// As if it had been started so long ago. Not once it publishes.
    fn since(mut self, uptime: Duration) -> Self {
        self.router = Router::new();
        Arc::get_mut(&mut self.app).unwrap().started_at -= uptime;
        self.router = http::router(self.app.clone());
        self
    }

    /// Runs the cleanup, as if the last one was long ago.
    async fn clean_up(&self) {
        *self.app.last_cleanup.lock().unwrap() = None;
        cleanup::run_if_due(&self.app).await;
    }

    fn media_dir(&self) -> PathBuf {
        self.data_dir.path().join("data/media")
    }

    async fn send(&self, request: Request<Body>) -> Response<Body> {
        self.router.clone().oneshot(request).await.unwrap()
    }

    async fn get(&self, path: &str) -> Response<Body> {
        self.send(Request::get(path).body(Body::empty()).unwrap())
            .await
    }

    async fn post(&self, path: &str, body: Value) -> Response<Body> {
        let request = Request::post(path)
            .header(header::ORIGIN, self.app.public_url.origin())
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        self.send(request).await
    }

    async fn set_up(&self) -> Response<Body> {
        let body = json!({ "code": self.app.setup_code, "password": PASSWORD });
        self.post("/api/setup", body).await
    }

    async fn sign_in(&self, password: &str) -> Response<Body> {
        self.post("/api/session", json!({ "password": password }))
            .await
    }

    /// The response to `GET /api/session` and the state in it.
    async fn session(&self, cookie: &str) -> (Response<Body>, String) {
        let request = Request::get("/api/session")
            // Browsers also send the cookies of other apps on localhost, whatever is in them.
            .header(
                header::COOKIE,
                format!("city=Zürich; {cookie}").into_bytes(),
            )
            .body(Body::empty())
            .unwrap();
        let mut response = self.send(request).await;
        assert_eq!(response.status(), StatusCode::OK);
        let state = json_body(&mut response).await["state"]
            .as_str()
            .unwrap()
            .to_owned();
        (response, state)
    }

    async fn state(&self, cookie: &str) -> String {
        self.session(cookie).await.1
    }

    async fn sql(&self, sql: &str) -> i64 {
        let sql = sql.to_owned();
        self.app
            .db
            .call(move |conn| conn.query_row(&sql, (), |row| row.get(0)))
            .await
            .unwrap()
    }
}

async fn read_body(response: &mut Response<Body>) -> Bytes {
    let body = std::mem::take(response.body_mut());
    to_bytes(body, usize::MAX).await.unwrap()
}

async fn json_body(response: &mut Response<Body>) -> Value {
    serde_json::from_slice(&read_body(response).await).unwrap()
}

async fn error(mut response: Response<Body>) -> String {
    json_body(&mut response).await["error"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn header_value(response: &Response<Body>, name: header::HeaderName) -> &str {
    response.headers()[name].to_str().unwrap()
}

/// The `name=value` part of the cookie that a response sets.
fn cookie(response: &Response<Body>) -> String {
    let cookie = header_value(response, header::SET_COOKIE);
    cookie.split(';').next().unwrap().to_owned()
}

#[tokio::test]
async fn set_up_sign_out_and_sign_in() {
    let server = Server::new();
    assert_eq!(server.state("").await, "setup");

    let response = server.set_up().await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let first = cookie(&response);
    assert_eq!(server.state(&first).await, "signed_in");
    assert_eq!(server.state("").await, "signed_out");
    assert_eq!(server.state("piggy_session=guess").await, "signed_out");

    let second = cookie(&server.sign_in(PASSWORD).await);
    let sign_out = Request::delete("/api/session")
        .header(header::ORIGIN, ORIGIN)
        .header(header::COOKIE, &first)
        .body(Body::empty())
        .unwrap();
    let response = server.send(sign_out).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        header_value(&response, header::SET_COOKIE),
        "piggy_session=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax"
    );
    assert_eq!(server.state(&first).await, "signed_out");
    assert_eq!(server.state(&second).await, "signed_in");
}

#[tokio::test]
async fn setup_needs_the_code_and_a_long_password() {
    let server = Server::new();
    let code = &server.app.setup_code;

    let body = json!({ "code": "0000-0000", "password": PASSWORD });
    let response = server.post("/api/setup", body).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(error(response).await.contains("setup code"));

    let body = json!({ "code": code, "password": "eleven char" });
    let response = server.post("/api/setup", body).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(error(response).await.contains("12 characters"));

    let response = server.sign_in(PASSWORD).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(server.state("").await, "setup");
}

#[tokio::test]
async fn setup_works_only_once() {
    let server = Server::new();
    let (first, second) = tokio::join!(server.set_up(), server.set_up());
    let mut statuses = [first.status(), second.status()];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::NO_CONTENT, StatusCode::CONFLICT]);
    assert_eq!(server.set_up().await.status(), StatusCode::CONFLICT);
    assert_eq!(server.sql("SELECT count(*) FROM session").await, 1);
}

#[tokio::test]
async fn secrets_are_not_stored() {
    let server = Server::new();
    let cookie = cookie(&server.set_up().await);
    let (_, token) = cookie.split_once('=').unwrap();
    assert_eq!(token.len(), 64);
    let (password_hash, token_hash): (String, Vec<u8>) = server
        .app
        .db
        .call(|conn| {
            conn.query_row(
                "SELECT password_hash, token_hash FROM owner, session",
                (),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
        })
        .await
        .unwrap();
    assert!(password_hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
    assert_eq!(token_hash.len(), 32);
}

#[tokio::test]
async fn cookie_is_secure_only_with_https() {
    for (public_url, attributes) in [
        (ORIGIN, "HttpOnly; SameSite=Lax"),
        (
            "https://piggy.example.com",
            "HttpOnly; SameSite=Lax; Secure",
        ),
    ] {
        let response = Server::with_public_url(public_url).set_up().await;
        let cookie = header_value(&response, header::SET_COOKIE);
        let expected = format!("; Path=/; Max-Age={SESSION_LIFETIME}; {attributes}");
        assert!(cookie.ends_with(&expected), "{cookie}");
    }
}

#[tokio::test]
async fn sessions_are_renewed_when_used_and_expire_otherwise() {
    let server = Server::new();
    let cookie_1 = cookie(&server.set_up().await);
    let (response, _) = server.session(&cookie_1).await;
    assert!(!response.headers().contains_key(header::SET_COOKIE));

    const AGE: &str = "UPDATE session SET expires_at = expires_at - 2 * 86400 RETURNING expires_at";
    let aged = server.sql(AGE).await;
    let (response, state) = server.session(&cookie_1).await;
    assert_eq!(state, "signed_in");
    assert_eq!(cookie(&response), cookie_1);
    let renewed = server.sql("SELECT expires_at FROM session").await;
    assert!(renewed >= aged + 2 * 86400);

    server
        .sql("UPDATE session SET expires_at = unixepoch() RETURNING 1")
        .await;
    assert_eq!(server.state(&cookie_1).await, "signed_out");

    // The next sign-in removes the expired row.
    server.sign_in(PASSWORD).await;
    assert_eq!(server.sql("SELECT count(*) FROM session").await, 1);
}

#[tokio::test]
async fn attempts_are_limited_even_in_parallel() {
    let server = Server::new();
    server.set_up().await;
    let responses = tokio::join!(
        server.sign_in("wrong"),
        server.sign_in("wrong"),
        server.sign_in("wrong"),
        server.sign_in("wrong"),
        server.sign_in("wrong"),
        server.sign_in("wrong"),
    );
    let mut responses = <[_; 6]>::from(responses);
    responses.sort_by_key(|response| response.status());
    let [wrong @ .., limited] = responses;
    for response in wrong {
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry_after: u64 = header_value(&limited, header::RETRY_AFTER).parse().unwrap();
    assert!((1..=60).contains(&retry_after));

    // The right password has to wait too.
    let response = server.sign_in(PASSWORD).await;
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn setup_attempts_are_limited() {
    let server = Server::new();
    for _ in 0..5 {
        let body = json!({ "code": "wrong", "password": PASSWORD });
        let response = server.post("/api/setup", body).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    let response = server.set_up().await;
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn success_resets_the_limit() {
    let server = Server::new();
    server.set_up().await;
    for _ in 0..2 {
        for _ in 0..4 {
            let response = server.sign_in("wrong").await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        }
        let response = server.sign_in(PASSWORD).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }
}

impl Browser<'_> {
    async fn change_password(&self, current: &str, new: &str) -> Response<Body> {
        let body = json!({ "current": current, "new": new }).to_string();
        self.send(Method::PUT, "/api/password", body).await
    }

    /// Starts a request whose body only arrives when the test sends it.
    async fn send_late(
        &self,
        path: &'static str,
    ) -> (
        oneshot::Sender<io::Result<String>>,
        impl Future<Output = Response<Body>>,
    ) {
        let (send, arrives) = oneshot::channel();
        let arrives = stream::once(async { arrives.await.unwrap() });
        let mut request = Box::pin(self.send(Method::POST, path, Body::from_stream(arrives)));
        let started = tokio::time::timeout(Duration::from_millis(100), request.as_mut()).await;
        assert!(started.is_err());
        (send, request)
    }
}

#[tokio::test]
async fn a_new_password_ends_all_other_sessions() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    let too_short = "Use a password with at least 12 characters.";
    for (current, new, problem) in [
        ("wrong", NEW_PASSWORD, "The current password is wrong."),
        (PASSWORD, "eleven char", too_short),
    ] {
        let response = laptop.change_password(current, new).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error(response).await, problem);
    }
    let stranger = server.browser("piggy_session=guess");
    let response = stranger.change_password(PASSWORD, NEW_PASSWORD).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(server.state(&phone.cookie).await, "signed_in");

    let mut here = laptop.events().await.into_body().into_data_stream();
    let mut there = phone.events().await.into_body().into_data_stream();
    assert!(here.next().await.is_some() && there.next().await.is_some());
    let response = laptop.change_password(PASSWORD, NEW_PASSWORD).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    // An open page notices it at once.
    assert!(there.next().await.is_none());
    assert!(here.next().now_or_never().is_none());
    assert_eq!(server.state(&laptop.cookie).await, "signed_in");
    assert_eq!(server.state(&phone.cookie).await, "signed_out");
    let response = server.sign_in(PASSWORD).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = server.sign_in(NEW_PASSWORD).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
}

#[test]
fn a_password_that_changes_after_the_check_does_not_sign_in() {
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    // With one thread for the database, this decides what happens first.
    let runtime = runtime.enable_all().max_blocking_threads(1).build();
    runtime.unwrap().block_on(async {
        let server = Server::new();
        let laptop = Browser::first(&server).await;
        let (go_on, wait) = std::sync::mpsc::channel::<()>();
        let busy = tokio::task::spawn_blocking(move || wait.recv());
        // It is about to read the old password.
        let mut sign_in = Box::pin(server.sign_in(PASSWORD));
        assert!(sign_in.as_mut().now_or_never().is_none());
        drop(go_on);
        let _ = busy.await;
        let response = laptop.change_password(PASSWORD, NEW_PASSWORD).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(sign_in.await.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(server.sql("SELECT count(*) FROM session").await, 1);
    });
}

#[tokio::test]
async fn only_one_of_two_password_changes_counts() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    // From two tabs, and then from two browsers.
    let both = async |one: &Browser<'_>, two: &Browser<'_>, current, new| {
        let (one, two) = tokio::join!(
            one.change_password(current, new),
            two.change_password(current, new),
        );
        let mut statuses = [one.status(), two.status()];
        statuses.sort();
        statuses
    };
    let statuses = both(&laptop, &laptop, PASSWORD, NEW_PASSWORD).await;
    let wrong = StatusCode::UNPROCESSABLE_ENTITY;
    assert_eq!(statuses, [StatusCode::NO_CONTENT, wrong]);
    let phone = cookie(&server.sign_in(NEW_PASSWORD).await);
    let phone = server.browser(&phone);
    let statuses = both(&laptop, &phone, NEW_PASSWORD, PASSWORD).await;
    let signed_out = StatusCode::UNAUTHORIZED;
    assert_eq!(statuses, [StatusCode::NO_CONTENT, signed_out]);
    assert_eq!(server.sql("SELECT count(*) FROM session").await, 1);
}

#[tokio::test]
async fn a_request_ends_with_its_session() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    let push = json!({ "mutations": [sync::save(&sync::id(), &[], &[])] });
    let requests = [
        ("/api/sync/push", push),
        ("/api/tokens", json!({ "name": "Late" })),
    ];
    let mut late = Vec::new();
    for (path, body) in requests {
        let (send, request) = phone.send_late(path).await;
        late.push((send, body, request));
    }
    let mut events = phone.events().await.into_body().into_data_stream();
    assert!(events.next().await.is_some());

    // This one leaves when the password is changed, before it gets the answer.
    let mut change = Box::pin(laptop.change_password(PASSWORD, NEW_PASSWORD));
    while change.as_mut().now_or_never().is_none()
        && server.sql("SELECT count(*) FROM session").await > 1
    {}
    drop(change);
    assert!(events.next().await.is_none());
    for (send, body, request) in late {
        send.send(Ok(body.to_string())).unwrap();
        assert_eq!(request.await.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(server.sql("SELECT count(*) FROM post").await, 0);
    assert_eq!(server.sql("SELECT count(*) FROM token").await, 0);
}

#[tokio::test]
async fn changing_the_password_has_the_limit_of_signing_in() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let guess = async || browser.change_password("wrong", PASSWORD).await.status();
    for _ in 0..2 {
        for _ in 0..4 {
            assert_eq!(guess().await, StatusCode::UNPROCESSABLE_ENTITY);
        }
        // The right one starts the count again.
        let response = browser.change_password(PASSWORD, PASSWORD).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }
    for _ in 0..5 {
        guess().await;
    }
    assert_eq!(guess().await, StatusCode::TOO_MANY_REQUESTS);
    let response = server.sign_in(PASSWORD).await;
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn writes_need_the_right_origin() {
    let server = Server::new();
    let cookie = cookie(&server.set_up().await);
    for origin in [
        None,
        Some("null"),
        Some("http://127.0.0.1:4747"),
        Some("https://localhost:4747"),
        Some("http://localhost:4747.example.com"),
    ] {
        for method in [Method::POST, Method::DELETE] {
            let mut request = Request::builder()
                .method(method)
                .uri("/api/session")
                .header(header::COOKIE, &cookie)
                .header(header::CONTENT_TYPE, "application/json");
            if let Some(origin) = origin {
                request = request.header(header::ORIGIN, origin);
            }
            let body = json!({ "password": PASSWORD }).to_string();
            let response = server.send(request.body(Body::from(body)).unwrap()).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{origin:?}");
            let error = error(response).await;
            assert!(
                error.contains(ORIGIN) && error.contains("http on localhost) with --public-url"),
                "{error}"
            );
        }
    }
    assert_eq!(server.state(&cookie).await, "signed_in");
}

#[tokio::test]
async fn the_api_answers_mistakes_with_json() {
    let server = Server::new();
    for path in ["/api", "/api/", "/api/missing", "/api/session/missing"] {
        let response = server.get(path).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        assert_eq!(header_value(&response, header::CACHE_CONTROL), "no-store");
        assert_eq!(error(response).await, "Not found.");
    }
    let response = server.post("/api/session", json!({ "pass": 1 })).await;
    assert!(response.status().is_client_error());
    assert!(!error(response).await.is_empty());
}

#[tokio::test]
async fn responses_have_security_headers() {
    let server = Server::new();
    for path in ["/", "/assets/missing.js", "/api/session", "/api/missing"] {
        let response = server.get(path).await;
        let policy = header_value(&response, header::CONTENT_SECURITY_POLICY);
        assert!(policy.starts_with("default-src 'self'; "), "{path}");
        assert_eq!(
            header_value(&response, header::X_CONTENT_TYPE_OPTIONS),
            "nosniff"
        );
        assert_eq!(
            header_value(&response, header::REFERRER_POLICY),
            "same-origin"
        );
        let opener = header::HeaderName::from_static("cross-origin-opener-policy");
        assert_eq!(header_value(&response, opener), "same-origin");
    }
    let response = server.get("/api/session").await;
    assert_eq!(header_value(&response, header::CACHE_CONTROL), "no-store");
}

#[tokio::test]
async fn paths_of_the_web_app_get_its_page_and_missing_files_do_not() {
    let server = Server::new();
    let mut root = server.get("/").await;
    let mut page = server.get("/drafts/some-id").await;
    assert_eq!(root.status(), page.status());
    if root.status() == StatusCode::OK {
        assert_eq!(header_value(&root, header::CONTENT_TYPE), "text/html");
        assert_eq!(header_value(&root, header::CACHE_CONTROL), "no-cache");
    } else {
        // The web app was not built.
        assert_eq!(root.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
    assert_eq!(read_body(&mut root).await, read_body(&mut page).await);

    for path in [
        "/assets/missing",
        "/assets/missing.js",
        "/missing.js",
        "/../Cargo.toml",
    ] {
        let response = server.get(path).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn a_share_without_the_service_worker_says_that_nothing_was_saved() {
    let server = Server::new();
    // A share menu sends no origin, and the page of another site its own.
    for origin in ["null", "https://elsewhere.example", ORIGIN] {
        let request = Request::post("/share")
            .header(header::ORIGIN, origin)
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=x")
            .body(Body::from("--x--"))
            .unwrap();
        let mut response = server.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            header_value(&response, header::CONTENT_TYPE),
            "text/html; charset=utf-8"
        );
        let page = String::from_utf8(read_body(&mut response).await.to_vec()).unwrap();
        assert!(page.contains("Piggy did not save what you shared"));
    }
    // The link is a page of the web app.
    let link = server.get("/share?text=Hello").await;
    assert_eq!(link.status(), server.get("/").await.status());
}

#[tokio::test]
async fn a_stuck_request_does_not_block_the_shutdown() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    client
        .write_all(b"POST /api/session HTTP/1.1\r\nHost: localhost\r\nOrigin: http://localhost:4747\r\nContent-Type: application/json\r\nContent-Length: 9\r\n\r\n{").unwrap();

    let stop = tokio::time::sleep(Duration::from_millis(100));
    let app = Server::new().app;
    let stopped = serve(listener, app, stop, Duration::from_millis(100));
    tokio::time::timeout(Duration::from_secs(5), stopped)
        .await
        .expect("the server stops")
        .unwrap();
}

#[tokio::test]
async fn an_open_event_stream_does_not_delay_the_shutdown() {
    let server = Server::new();
    let cookie = cookie(&server.set_up().await);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let client = tokio::task::spawn_blocking(move || {
        let mut client = TcpStream::connect(address).unwrap();
        let request =
            format!("GET /api/sync/events HTTP/1.1\r\nHost: localhost\r\nCookie: {cookie}\r\n\r\n");
        client.write_all(request.as_bytes()).unwrap();
        let mut received = String::new();
        while !received.contains("data: 0") {
            let mut buffer = [0; 1024];
            let length = client.read(&mut buffer).unwrap();
            assert_ne!(length, 0, "{received}");
            received.push_str(str::from_utf8(&buffer[..length]).unwrap());
        }
        stop.send(()).unwrap();
        // Returns when the server has closed the connection.
        client.read_to_string(&mut received).unwrap();
        received
    });

    let start = Instant::now();
    let grace = Duration::from_secs(30);
    let stopped = async { stopped.await.unwrap() };
    serve(listener, server.app.clone(), stopped, grace)
        .await
        .unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
    let received = client.await.unwrap().to_ascii_lowercase();
    assert!(received.contains("x-accel-buffering: no"), "{received}");
}
