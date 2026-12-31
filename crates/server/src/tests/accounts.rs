//! Accounts that Piggy publishes to by itself. Mastodon is a fake one here.

use tokio::sync::oneshot;

use super::{
    connections::capture_log,
    fake::{Fake, KEY, NEW_KEY, Reaction},
    mastodon::OTHER_KEY,
    publishing::publish,
    sync::{Browser, with_id},
    *,
};
use crate::auth::lock;

const NOT_CONNECTED: &str = "This channel is not connected any more.";

impl Browser<'_> {
    async fn add_account(&self, server: &str, token: &str) -> Response<Body> {
        let body = json!({ "network": "mastodon", "server": server, "token": token });
        self.send(Method::POST, "/api/accounts", body.to_string())
            .await
    }

    /// Connects an account of the fake Mastodon, and returns the id of its channel.
    pub async fn connect_mastodon(&self, fake: &Fake, token: &str) -> String {
        let mut response = self.add_account(fake.url.as_str(), token).await;
        assert_eq!(response.status(), StatusCode::OK);
        let account = json_body(&mut response).await;
        fake.take();
        account["channel"].as_str().unwrap().to_owned()
    }

    async fn replace_login(&self, channel: &str, server: &str, token: &str) -> Response<Body> {
        let path = format!("/api/accounts/{channel}");
        let body = json!({ "network": "mastodon", "server": server, "token": token });
        self.send(Method::PUT, &path, body.to_string()).await
    }

    pub async fn accounts(&self) -> Value {
        let path = "/api/accounts";
        json_body(&mut self.send(Method::GET, path, Body::empty()).await).await
    }

    pub async fn refresh_account(&self, channel: &str) -> Response<Body> {
        let path = format!("/api/accounts/{channel}/refresh");
        self.send(Method::POST, &path, Body::empty()).await
    }

    pub async fn remove_account(&self, channel: &str) {
        let path = format!("/api/accounts/{channel}");
        let response = self.send(Method::DELETE, &path, Body::empty()).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }

    /// What the server says about a channel.
    pub async fn channel_data(&self, id: &str) -> Value {
        let mut channels = self.rows("channel").await.into_iter();
        channels.find(|(channel, _)| channel == id).unwrap().1
    }
}

#[tokio::test]
async fn an_account_becomes_a_channel() {
    let fake = Fake::start().await;
    fake.service().mastodon.limit = 1_000;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    assert_eq!(browser.accounts().await, json!([]));

    // People copy the address of a page.
    let address = format!(" {}@bakery/1?a=b ", fake.url);
    let mut response = browser.add_account(&address, &format!(" {KEY}\n")).await;
    assert_eq!(response.status(), StatusCode::OK);
    let account = json_body(&mut response).await;
    assert_eq!(
        fake.take(),
        [
            "GET /api/v2/instance",
            "GET /api/v1/apps/verify_credentials",
            "GET /api/v1/accounts/verify_credentials",
        ]
    );
    let channel = account["channel"].as_str().unwrap();
    assert_eq!(
        account,
        json!({
            "channel": channel, "network": "mastodon", "server": fake.url.as_str(),
            "checked_at": account["checked_at"], "error": null,
        })
    );
    assert_eq!(browser.accounts().await, json!([account]));
    assert_eq!(
        browser.channel_data(channel).await,
        json!({
            "service": "direct", "platform": "mastodon", "name": "The Bakery",
            "handle": "bakery@example.social", "kind": null, "state": "ready", "note": null,
            "text_limit": 1_000, "reminders": "never", "default_reminder": false, "slots": null,
            "boards": null, "schema": null, "tools": [], "defaults": {},
        })
    );

    // The account has a new limit since.
    fake.service().mastodon.limit = 2_000;
    let mut refreshed = browser.refresh_account(channel).await;
    assert_eq!(json_body(&mut refreshed).await["error"], Value::Null);
    let data = browser.channel_data(channel).await;
    assert_eq!(data["text_limit"], 2_000);
}

#[tokio::test]
async fn a_login_that_does_not_work_is_not_stored() {
    let fake = Fake::start().await;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let url = fake.url.as_str();
    let no_address = "Enter the address of your Mastodon server. It starts with https://, such as https://mastodon.social.";
    for (address, token, problem) in [
        ("", KEY, no_address),
        ("https://", KEY, no_address),
        ("ftp://example.social", KEY, no_address),
        // Everybody on the way could read the access token.
        ("http://example.social", KEY, no_address),
        ("http://192.168.1.10", KEY, no_address),
        ("https://me:secret@example.social", KEY, no_address),
        ("@me@", KEY, no_address),
        (url, " ", "Enter the access token."),
        (
            url,
            "wrong",
            "Mastodon does not accept this access token. Copy it again from the application in Mastodon.",
        ),
        (
            "http://localhost:1",
            KEY,
            "Mastodon cannot be reached at the moment.",
        ),
    ] {
        let response = browser.add_account(address, token).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error(response).await, problem, "{address} {token}");
    }

    let blog = || Reaction::Answer(200, &[], json!({ "name": "A blog" }));
    let nothing = || Reaction::Answer(404, &[], json!("<html>"));
    for reaction in [blog(), nothing()] {
        fake.next("GET /api/v2/instance", reaction);
        let problem = error(browser.add_account(url, KEY).await).await;
        assert_eq!(problem, "There is no Mastodon at this address.");
    }

    // Piggy could publish with this, but it could not look for a post.
    fake.service().mastodon.scopes = Some(vec!["profile", "write"]);
    assert_eq!(
        error(browser.add_account(url, KEY).await).await,
        "The access token does not allow everything that Piggy needs. Change the application in Mastodon so that it has read:statuses too, and copy its new access token."
    );
    assert_eq!(browser.accounts().await, json!([]));
    assert_eq!(browser.rows("channel").await, []);

    // These include what Piggy needs, and an old server does not say it.
    for scopes in [Some(vec!["read", "write"]), None] {
        fake.service().mastodon.scopes = scopes;
        browser.connect_mastodon(&fake, KEY).await;
    }
}

#[tokio::test]
async fn a_server_is_found_by_the_handle_that_the_user_has_there() {
    let fake = Fake::start().await;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let url = fake.url.as_str();
    let host = url.trim_start_matches("http://").trim_end_matches('/');
    for address in [
        format!("@bakery@{host}"),
        format!(" bakery@{host}/ "),
        // The address of the profile.
        format!("{url}@bakery"),
        format!("{host}/@bakery@example.social"),
    ] {
        let response = browser.add_account(&address, KEY).await;
        assert_eq!(response.status(), StatusCode::OK, "{address}");
        assert_eq!(browser.accounts().await[0]["server"], url);
    }
}

#[tokio::test]
async fn a_login_does_not_wait_as_long_as_a_post() {
    let fake = Fake::start().await;
    let login_timeout = Duration::from_millis(500);
    let server = Server::with_services(services::Options {
        login_timeout,
        ..fake.options()
    });
    let browser = Browser::first(&server).await;
    let late = "Mastodon did not answer in time.";
    let start = Instant::now();
    fake.next("GET /api/v2/instance", Reaction::Silent);
    let response = browser.add_account(fake.url.as_str(), KEY).await;
    assert_eq!(error(response).await, late);
    let channel = browser.connect_mastodon(&fake, KEY).await;
    fake.next("GET /api/v2/instance", Reaction::Silent);
    let mut refreshed = browser.refresh_account(&channel).await;
    assert_eq!(json_body(&mut refreshed).await["error"], late);
    assert!(start.elapsed() < Duration::from_secs(5));

    server.publisher();
    let (go_on, ready) = oneshot::channel();
    fake.next("POST /api/v1/statuses", Reaction::Wait(ready));
    let post = browser.draft("Fresh bread", &[&channel]).await;
    browser
        .push(publish(&post, "Fresh bread", None, &[&channel]))
        .await;
    fake.until("POST /api/v1/statuses").await;
    tokio::time::sleep(2 * login_timeout).await;
    go_on.send(None).unwrap();
    browser.wait(&post, &channel, "published").await;
}

#[tokio::test]
async fn an_access_token_is_not_sent_to_another_server() {
    let (fake, other) = (Fake::start().await, Fake::start().await);
    let location: &'static str = String::leak(format!("{}api/v2/instance", other.url));
    let headers: &'static [_] = Vec::leak(vec![("location", location)]);
    let server = Server::new();
    let browser = Browser::first(&server).await;
    fake.next("GET ", Reaction::Answer(302, headers, json!({})));
    let target = other.url.as_str().trim_end_matches('/');
    assert_eq!(
        error(browser.add_account(fake.url.as_str(), KEY).await).await,
        format!(
            "The address of Mastodon leads to {target}. Piggy does not send the access token there. If that is the right address, enter it instead."
        )
    );
    assert_eq!(other.take(), [""; 0]);
}

#[tokio::test]
async fn an_account_stays_the_same_channel() {
    let fake = Fake::start().await;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let bakery = browser.connect_mastodon(&fake, KEY).await;
    let cafe = browser.connect_mastodon(&fake, OTHER_KEY).await;
    assert_ne!(bakery, cafe);
    // It has no other name.
    assert_eq!(browser.channel_data(&cafe).await["name"], "cafe");
    server.publisher();
    let post = browser.draft("Fresh bread", &[&bakery]).await;
    let mut request = publish(&post, "Fresh bread", None, &[&bakery]);
    let settings = json!({ "visibility": "unlisted" });
    request["deliveries"][0]["settings"] = settings.clone();
    let choice = json!({
        "type": "save_settings", "post": post, "channel": bakery, "settings": settings,
    });
    browser.push(with_id(choice)).await;
    browser.push(request).await;
    browser.wait(&post, &bakery, "published").await;

    browser.remove_account(&bakery).await;
    assert_eq!(browser.channel_data(&bakery).await["state"], "gone");
    assert_eq!(browser.channel_data(&cafe).await["state"], "ready");
    let left = browser.accounts().await;
    assert_eq!(left.as_array().unwrap().len(), 1);
    assert_eq!(left[0]["channel"], *cafe);
    let refreshed = browser.refresh_account(&bakery).await;
    assert_eq!(refreshed.status(), StatusCode::NOT_FOUND);
    let post = browser.draft("Fresh cake", &[&bakery]).await;
    browser
        .push(publish(&post, "Fresh cake", None, &[&bakery]))
        .await;
    let delivery = browser.wait(&post, &bakery, "failed").await;
    assert_eq!(delivery["error"], NOT_CONNECTED);

    assert_eq!(browser.connect_mastodon(&fake, NEW_KEY).await, bakery);
    let channel = browser.channel_data(&bakery).await;
    assert_eq!(channel["state"], "ready");
    assert_eq!(channel["defaults"], settings);
    browser.retry(&post, "Fresh cake", &bakery).await;
    browser.wait(&post, &bakery, "published").await;
    assert_eq!(browser.accounts().await.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_login_is_not_replaced_by_that_of_another_account() {
    let fake = Fake::start().await;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let bakery = browser.connect_mastodon(&fake, KEY).await;
    let cafe = browser.connect_mastodon(&fake, OTHER_KEY).await;
    // Posts can still wait for it, and must not go out.
    browser.remove_account(&cafe).await;
    let before = (browser.accounts().await, browser.rows("channel").await);

    let url = fake.url.as_str();
    let response = browser.replace_login(&bakery, url, OTHER_KEY).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        error(response).await,
        "This belongs to another account, cafe (@cafe@example.social). Nothing was changed."
    );
    let after = (browser.accounts().await, browser.rows("channel").await);
    assert_eq!(after, before);

    let mut response = browser.replace_login(&bakery, url, NEW_KEY).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json_body(&mut response).await["channel"], *bakery);
}

#[tokio::test]
async fn a_new_login_does_not_bring_back_an_account_that_was_removed() {
    let fake = Fake::start().await;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let channel = browser.connect_mastodon(&fake, KEY).await;
    let (go_on, ready) = oneshot::channel();
    fake.next("GET /api/v2/instance", Reaction::Wait(ready));
    let remove = async {
        fake.until("GET /api/v2/instance").await;
        browser.remove_account(&channel).await;
        go_on.send(None).unwrap();
    };
    let replace = browser.replace_login(&channel, fake.url.as_str(), NEW_KEY);
    let (response, ()) = tokio::join!(replace, remove);
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(error(response).await, "This account is not connected.");
    assert_eq!(browser.accounts().await, json!([]));
    assert_eq!(browser.channel_data(&channel).await["state"], "gone");
    // Adding it does.
    assert_eq!(browser.connect_mastodon(&fake, NEW_KEY).await, channel);
}

#[tokio::test]
async fn an_account_whose_login_stops_working_has_to_be_connected_again() {
    let fake = Fake::start().await;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let channel = browser.connect_mastodon(&fake, KEY).await;
    server.publisher();
    let gone = || Reaction::Answer(401, &[], json!({ "error": "The access token was revoked" }));
    let note =
        "Mastodon does not accept the access token any more. Replace it in the settings of Piggy.";

    // A server that is down says nothing about the login.
    let down = Reaction::Answer(503, &[], json!({}));
    fake.next("GET /api/v2/instance", down);
    let mut refreshed = browser.refresh_account(&channel).await;
    let error = json_body(&mut refreshed).await["error"].take();
    assert_eq!(
        error,
        "Mastodon has a problem at the moment (503 Service Unavailable)."
    );
    assert_eq!(browser.channel_data(&channel).await["state"], "ready");

    let is_lost = async || {
        assert_eq!(browser.accounts().await[0]["error"], note);
        let data = browser.channel_data(&channel).await;
        assert_eq!(
            (&data["state"], &data["note"]),
            (&json!("reconnect"), &json!(note))
        );
    };
    fake.next("POST /api/v1/statuses", gone());
    let post = browser.draft("Fresh bread", &[&channel]).await;
    browser.retry(&post, "Fresh bread", &channel).await;
    let delivery = browser.wait(&post, &channel, "failed").await;
    assert_eq!(delivery["error"], note);
    is_lost().await;
    // Another try would not help.
    fake.take();
    browser.retry(&post, "Fresh bread", &channel).await;
    browser.wait(&post, &channel, "failed").await;
    assert_eq!(fake.take(), [""; 0]);

    browser.connect_mastodon(&fake, NEW_KEY).await;
    assert_eq!(browser.accounts().await[0]["error"], Value::Null);
    let data = browser.channel_data(&channel).await;
    assert_eq!(
        (&data["state"], &data["note"]),
        (&json!("ready"), &Value::Null)
    );
    fake.next("GET /api/v2/instance", gone());
    browser.refresh_account(&channel).await;
    is_lost().await;
}

#[tokio::test]
async fn a_slow_check_says_nothing_about_a_new_login() {
    let fake = Fake::start().await;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let channel = browser.connect_mastodon(&fake, KEY).await;
    let (go_on, ready) = oneshot::channel();
    fake.next("GET /api/v2/instance", Reaction::Wait(ready));
    let connect_again = async {
        fake.until("GET /api/v2/instance").await;
        browser.connect_mastodon(&fake, NEW_KEY).await;
        let revoked = Reaction::Answer(401, &[], json!({}));
        go_on.send(Some(revoked)).unwrap();
    };
    let (mut refreshed, ()) = tokio::join!(browser.refresh_account(&channel), connect_again);
    assert_eq!(json_body(&mut refreshed).await["error"], Value::Null);
    assert_eq!(browser.channel_data(&channel).await["state"], "ready");
}

#[tokio::test]
async fn an_access_token_never_leaves_the_server_again() {
    let (log, _guard) = capture_log();
    let fake = Fake::start().await;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    tracing::info!("the log works");
    let mut answers = Vec::new();
    // A server that repeats the token in its answers.
    let talkative = |status| {
        let message = format!("The token {KEY} is wrong");
        Reaction::Answer(status, &[], json!({ "error": message, "domain": message }))
    };
    let url = fake.url.as_str();
    for status in [200, 400, 401, 403, 429, 500] {
        fake.next("", talkative(status));
        answers.push(browser.add_account(url, KEY).await);
        fake.next("GET /api/v1/", talkative(status));
        answers.push(browser.add_account(url, KEY).await);
        fake.service().reactions.clear();
    }
    let wrong = json!({ "network": "mastodon", "server": [], "token": KEY }).to_string();
    answers.push(browser.send(Method::POST, "/api/accounts", wrong).await);
    answers.push(browser.add_account(url, KEY).await);
    let channel = browser.connect_mastodon(&fake, KEY).await;
    for status in [400, 429, 500] {
        fake.next("GET /api/v2/instance", talkative(status));
        answers.push(browser.refresh_account(&channel).await);
        answers.push(
            browser
                .send(Method::GET, "/api/accounts", Body::empty())
                .await,
        );
    }
    server.publisher();
    let post = browser.draft("Look", &[&channel]).await;
    for reaction in [
        talkative(400),
        talkative(500),
        talkative(401),
        Reaction::Lost,
    ] {
        fake.next("POST /api/v1/statuses", reaction);
        browser.connect_mastodon(&fake, KEY).await;
        browser.retry(&post, "Look", &channel).await;
        let is_known = |delivery: &Value| {
            let states = ["failed", "published"];
            states.iter().any(|state| delivery["state"] == *state)
        };
        browser.wait_until(&post, &channel, is_known).await;
    }
    answers.push(
        browser
            .send(Method::GET, "/api/accounts", Body::empty())
            .await,
    );
    let pull = "/api/sync/pull?since=0";
    answers.push(browser.send(Method::GET, pull, Body::empty()).await);
    for mut answer in answers {
        let body = String::from_utf8(read_body(&mut answer).await.to_vec()).unwrap();
        assert!(!body.contains(KEY), "{body}");
        assert!(!format!("{:?}", answer.headers()).contains(KEY));
    }
    let log = String::from_utf8(lock(&log).clone()).unwrap();
    assert!(log.contains("the log works"));
    assert!(!log.contains(KEY), "{log}");
}

/// Otherwise it would forget all accounts.
#[tokio::test]
async fn accounts_are_not_a_connection() {
    let fake = Fake::start().await;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let channel = browser.connect_mastodon(&fake, KEY).await;
    let path = "/api/connections/direct";
    let body = json!({ "api_key": KEY }).to_string();
    for method in [Method::PUT, Method::DELETE] {
        let response = browser.send(method, path, body.clone()).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    assert_eq!(browser.channel_data(&channel).await["state"], "ready");
}
