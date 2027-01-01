//! What Piggy asks the services for, and who gets to see the keys.

use std::sync::Mutex;

use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::FutureExt;
use tokio::sync::oneshot;

use super::{
    fake::{Fake, KEY, Reaction, buffer_channel, postiz_channel},
    media::{MOVIE, upload, upload_png},
    publishing::publish,
    sync::{Browser, id, save, segment},
    *,
};
use crate::{auth::lock, time::unix_now};

impl Browser<'_> {
    pub async fn connect(&self, service: &str, body: Value) -> Response<Body> {
        let path = format!("/api/connections/{service}");
        self.send(Method::PUT, &path, body.to_string()).await
    }

    pub async fn connections(&self) -> Value {
        let path = "/api/connections";
        json_body(&mut self.send(Method::GET, path, Body::empty()).await).await
    }

    /// Connects the fake Postiz and starts to publish.
    pub async fn connect_postiz(&self, fake: &Fake) {
        fake.service().channels = vec![postiz_channel("b1", "bluesky")];
        let body = json!({ "url": fake.url.as_str(), "api_key": KEY });
        let response = self.connect("postiz", body).await;
        assert_eq!(response.status(), StatusCode::OK);
        self.server.publisher();
        fake.take();
    }

    /// Saves a post with a file, and returns what publishes it.
    pub async fn draft_with(
        &self,
        media: &str,
        alt_text: &str,
        channels: &[&str],
    ) -> (String, Value) {
        let post = self.draft("Look", channels).await;
        let with_media = json!({ "id": post, "text": "Look", "media_ids": [media] });
        self.push(save(&post, &[segment(&post, "Look")], &[with_media]))
            .await;
        let alt_text_saved = json!({
            "id": id(), "type": "save_alt_text", "media": media, "post": post, "base": "", "text": alt_text,
        });
        self.push(alt_text_saved).await;
        let mut request = publish(&post, "Look", None, channels);
        for delivery in request["deliveries"].as_array_mut().unwrap() {
            delivery["segments"][0]["media"] = json!([{ "id": media, "alt_text": alt_text }]);
        }
        (post, request)
    }
}

/// A video that is so long that it goes to Buffer in parts.
fn movie() -> Vec<u8> {
    let mut movie = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom".to_vec();
    movie.extend((0..).take(MOVIE - movie.len()));
    movie
}

#[tokio::test]
async fn buffer_is_connected_with_two_requests() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    let nothing = json!({ "buffer": null, "postiz": null });
    assert_eq!(browser.connections().await, nothing);

    let response = browser
        .connect("buffer", json!({ "api_key": "wrong" }))
        .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        error(response).await,
        "Buffer does not accept this API key."
    );
    assert_eq!(browser.connections().await, nothing);
    fake.take();

    {
        let mut service = fake.service();
        let mut page = buffer_channel("f1", "facebook");
        page["type"] = "group".into();
        page["displayName"] = "The Bakery".into();
        page["hasActiveMemberDevice"] = false.into();
        service.channels[1]["isLocked"] = true.into();
        service.channels[2]["metadata"] = json!({ "maxCharacters": 11_000 });
        service.channels.push(page);
        service.channels.push(buffer_channel("s1", "startPage"));
    }
    let key = json!({ "api_key": format!(" {KEY}\n") });
    let mut response = browser.connect("buffer", key).await;
    assert_eq!(response.status(), StatusCode::OK);
    let connection = json_body(&mut response).await;
    assert_eq!(fake.take(), ["Account", "Channels"]);
    assert_eq!(connection["account"], "Bakery");
    assert_eq!(browser.connections().await["buffer"], connection);

    let channels = browser.rows("channel").await;
    let channels: Vec<&Value> = channels.iter().map(|(_, channel)| channel).collect();
    let of = |platform: &str| *channels.iter().find(|c| c["platform"] == platform).unwrap();
    assert_eq!(channels.len(), 4);
    assert_eq!(
        (&of("twitter")["name"], &of("twitter")["state"]),
        (&json!("twitter"), &json!("ready"))
    );
    assert_eq!(of("linkedin")["state"], "reconnect");
    assert_eq!(of("mastodon")["text_limit"], 11_000);
    let group = of("facebook");
    assert_eq!(
        (&group["name"], &group["handle"]),
        (&json!("The Bakery"), &json!("facebook"))
    );
    assert_eq!(
        (&group["reminders"], &group["default_reminder"]),
        (&json!("always"), &json!(true))
    );
    assert_eq!(
        group["note"],
        "Buffer cannot send you reminders, because nobody is signed in to its phone app."
    );

    // The channels stay the same ones after the service was away.
    let before = browser.rows("channel").await;
    let path = "/api/connections/buffer";
    let response = browser.send(Method::DELETE, path, Body::empty()).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let gone = browser.rows("channel").await;
    assert!(gone.iter().all(|(_, channel)| channel["state"] == "gone"));
    browser.connect("buffer", json!({ "api_key": KEY })).await;
    assert_eq!(browser.rows("channel").await.len(), before.len());
    assert!(
        before
            .iter()
            .all(|row| gone.iter().any(|(id, _)| *id == row.0))
    );
}

#[tokio::test]
async fn a_connection_knows_how_many_channels_it_has() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    fake.service().channels = Vec::new();
    let mut response = browser.connect("buffer", json!({ "api_key": KEY })).await;
    assert_eq!(json_body(&mut response).await["channels"], 0);
    // These are not in Buffer.
    fake.service().channels = vec![postiz_channel("b1", "bluesky")];
    let body = json!({ "url": fake.url.as_str(), "api_key": KEY });
    browser.connect("postiz", body).await;
    let connections = browser.connections().await;
    assert_eq!(connections["buffer"]["channels"], 0);
    assert_eq!(connections["postiz"]["channels"], 1);

    let refresh = "/api/connections/postiz/refresh";
    fake.service().channels = Vec::new();
    let mut response = browser.send(Method::POST, refresh, Body::empty()).await;
    assert_eq!(json_body(&mut response).await["channels"], 0);
    // Piggy still knows the one that is gone.
    assert_eq!(browser.rows("channel").await.len(), 1);
}

#[tokio::test]
async fn postiz_is_found_at_every_address_that_people_use() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    fake.service().channels = vec![postiz_channel("b1", "bluesky")];
    let url = fake.url.as_str().trim_end_matches('/');
    let api = format!("{url}/api/public/v1");
    for address in [
        url.to_owned(),
        format!("{url}/"),
        format!(" {url}/api/ "),
        format!("{api}/"),
        format!("{url}/?tab=settings"),
        format!("{url}/launches"),
        format!("{url}/settings/developers/"),
        url.trim_start_matches("http://").to_owned(),
    ] {
        let body = json!({ "url": address, "api_key": KEY });
        let mut response = browser.connect("postiz", body).await;
        let connection = json_body(&mut response).await;
        assert_eq!(
            (&connection["url"], &connection["account"]),
            (&json!(api), &json!("Bakery"))
        );
    }
    let (_, channel) = browser.rows("channel").await.remove(0);
    assert_eq!(
        (&channel["platform"], &channel["handle"]),
        (&json!("bluesky"), &json!("bluesky"))
    );
    assert_eq!(channel["text_limit"], 300);
    assert_eq!(channel["tools"][0]["name"], "flairs");

    for (address, problem) in [
        (
            "ftp://example.com",
            "Enter the address of your Postiz, such as https://postiz.example.com.",
        ),
        (
            "http://127.0.0.1:1",
            "Postiz cannot be reached at the moment.",
        ),
    ] {
        let body = json!({ "url": address, "api_key": KEY });
        let response = browser.connect("postiz", body).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let error = error(response).await;
        assert!(error.starts_with(problem), "{error}");
    }
    let no_postiz = |status| {
        for _ in 0..2 {
            fake.next("GET ", Reaction::Answer(status, &[], json!("<html>")));
        }
        browser.connect("postiz", json!({ "url": url, "api_key": KEY }))
    };
    let problem = error(no_postiz(404).await).await;
    assert_eq!(problem, "There is no Postiz at this address.");
    let problem = error(no_postiz(502).await).await;
    assert!(
        problem.starts_with("Postiz has a problem at the moment"),
        "{problem}"
    );
    // The connection that works is still there.
    assert_eq!(browser.connections().await["postiz"]["url"], api);

    // Other programs can be at the same address.
    let there = |json| Reaction::Answer(200, &[], json);
    let connected = json!({ "connected": true });
    fake.next("GET /tools/api/public/v1/is-connected", there(connected));
    fake.next("GET /tools/api/public/v1/integrations", there(json!([])));
    let me = json!({ "organization": { "name": "Tools" } });
    fake.next("GET /tools/api/public/v1/me", there(me));
    let body = json!({ "url": format!("{url}/tools/settings"), "api_key": KEY });
    let mut response = browser.connect("postiz", body).await;
    let connection = json_body(&mut response).await;
    assert_eq!(connection["url"], format!("{url}/tools/api/public/v1"));
}

#[tokio::test]
async fn a_redirect_does_not_take_the_key_to_another_server() {
    let (fake, other) = (Fake::start().await, Fake::start().await);
    let location: &'static str = String::leak(format!("{}api/public/v1/is-connected", other.url));
    let headers: &'static [_] = Vec::leak(vec![("location", location)]);
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    for _ in 0..2 {
        fake.next("GET ", Reaction::Answer(302, headers, json!({})));
    }
    let body = json!({ "url": fake.url.as_str(), "api_key": KEY });
    let problem = error(browser.connect("postiz", body).await).await;
    let target = other.url.as_str().trim_end_matches('/');
    assert_eq!(
        problem,
        format!(
            "The address of Postiz leads to {target}. Piggy does not send the API key there. If that is the right address, enter it instead."
        )
    );
    assert_eq!(other.take(), [""; 0]);

    // Buffer tells where to send the parts of a file. That has to be Buffer too.
    let location: &'static str = String::leak(format!("{}uploads/file-1", other.url));
    let headers: &'static [_] = Vec::leak(vec![("location", location)]);
    browser.connect("buffer", json!({ "api_key": KEY })).await;
    server.publisher();
    let (x, video) = (browser.channel("twitter").await, id());
    upload(&browser, &video, movie()).await;
    let (post, request) = browser.draft_with(&video, "", &[&x]).await;
    fake.next("POST /uploads", Reaction::Answer(201, headers, json!({})));
    browser.push(request).await;
    browser.wait(&post, &x, "failed").await;
    assert_eq!(other.take(), [""; 0]);
}

/// Everything that Piggy logs on this thread, no matter how detailed.
pub fn capture_log() -> (Arc<Mutex<Vec<u8>>>, tracing::subscriber::DefaultGuard) {
    struct Log(Arc<Mutex<Vec<u8>>>);
    impl Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            lock(&self.0).write(bytes)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let log = Arc::new(Mutex::default());
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || Log(writer.clone()));
    (log, tracing::subscriber::set_default(subscriber.finish()))
}

#[tokio::test]
async fn keys_never_leave_the_server_again() {
    let (log, _guard) = capture_log();
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    tracing::info!("the log works");
    let mut answers = Vec::new();
    // Services that repeat the key in their answers.
    let talkative = |status| {
        let message = format!("The key {KEY} is wrong");
        let json =
            json!({ "message": message, "errors": [{ "message": message }], "connected": true });
        Reaction::Answer(status, &[], json)
    };
    let postiz = json!({ "url": fake.url.as_str(), "api_key": KEY });
    for status in [200, 400, 401, 403, 429, 500] {
        for _ in 0..3 {
            fake.next("", talkative(status));
        }
        answers.push(browser.connect("buffer", json!({ "api_key": KEY })).await);
        answers.push(browser.connect("postiz", postiz.clone()).await);
        fake.service().reactions.clear();
    }
    answers.push(browser.connect("postiz", json!({ "api_key": KEY })).await);
    answers.push(browser.connect("buffer", json!({ "api_key": KEY })).await);
    answers.push(browser.connect("postiz", postiz).await);
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Look", &[&x]).await;
    for reaction in [talkative(400), talkative(401), Reaction::Lost] {
        fake.next("CreatePost", reaction);
        browser.push(publish(&post, "Look", None, &[&x])).await;
        let looked = |delivery: &Value| {
            ["failed", "scheduled"]
                .iter()
                .any(|state| delivery["state"] == *state)
        };
        browser.wait_until(&post, &x, looked).await;
        fake.service().posts.clear();
    }
    for path in ["/api/connections", "/api/sync/pull?since=0"] {
        answers.push(browser.send(Method::GET, path, Body::empty()).await);
    }
    for mut answer in answers {
        let body = String::from_utf8(read_body(&mut answer).await.to_vec()).unwrap();
        assert!(!body.contains(KEY), "{body}");
        assert!(!format!("{:?}", answer.headers()).contains(KEY));
    }
    let log = String::from_utf8(lock(&log).clone()).unwrap();
    assert!(log.contains("the log works"));
    assert!(!log.contains(KEY), "{log}");
}

#[tokio::test]
async fn a_file_goes_to_buffer_once_for_all_channels() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    browser.connect("buffer", json!({ "api_key": KEY })).await;
    server.publisher();
    fake.take();
    let (x, l) = (
        browser.channel("twitter").await,
        browser.channel("linkedin").await,
    );
    let image = id();
    upload_png(&browser, &image).await;
    let (post, request) = browser.draft_with(&image, "A loaf", &[&x, &l]).await;
    browser.push(request).await;
    for channel in [&x, &l] {
        browser.wait(&post, channel, "scheduled").await;
    }
    // The name has an extension, because Buffer looks at it.
    let metadata = fake.service().requests[0].headers["upload-metadata"].clone();
    let name = metadata.to_str().unwrap().split([' ', ',']).nth(1).unwrap();
    assert_eq!(
        STANDARD.decode(name).unwrap(),
        format!("{image}.png").as_bytes()
    );
    assert_eq!(fake.take(), ["POST /uploads", "CreatePost", "CreatePost"]);

    let (post, request) = browser.draft_with(&image, "A loaf", &[&x]).await;
    browser.push(request).await;
    browser.wait(&post, &x, "scheduled").await;
    assert_eq!(
        fake.last("CreatePost")["variables"]["input"]["assets"],
        json!([{ "image": { "id": "file-1", "metadata": { "altText": "A loaf" } } }])
    );
    assert_eq!(fake.take(), ["CreatePost"]);
}

#[tokio::test]
async fn a_long_video_goes_to_buffer_in_parts() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    browser.connect("buffer", json!({ "api_key": KEY })).await;
    server.publisher();
    let (x, video) = (browser.channel("twitter").await, id());
    upload(&browser, &video, movie()).await;
    let (post, request) = browser.draft_with(&video, "", &[&x]).await;
    fake.take();

    // One part arrives without an answer, and the next one does not arrive.
    let part = "PATCH /uploads/file-1";
    fake.next(part, Reaction::Lost);
    fake.next(part, Reaction::Answer(503, &[], json!({})));
    browser.push(request).await;
    browser.wait(&post, &x, "scheduled").await;
    let sizes: Vec<usize> = {
        let service = fake.service();
        let parts = service
            .requests
            .iter()
            .filter(|request| request.name == part);
        parts.map(|request| request.body.len()).collect()
    };
    assert_eq!(sizes, [48, 48, 48, 4]);
    let metadata = fake.service().requests[0].headers["upload-metadata"].clone();
    // `org` is the organization.
    assert!(metadata.to_str().unwrap().ends_with(",organizationId b3Jn"));
    assert_eq!(fake.count("HEAD /uploads/file-1"), 2);
    assert_eq!(fake.service().files["file-1"], movie());
    assert_eq!(
        fake.last("CreatePost")["variables"]["input"]["assets"],
        json!([{ "video": { "id": "file-1" } }])
    );
}

#[tokio::test]
async fn an_upload_that_never_gets_through_fails() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    browser.connect("buffer", json!({ "api_key": KEY })).await;
    server.publisher();
    let (x, video) = (browser.channel("twitter").await, id());
    upload(&browser, &video, movie()).await;
    let (post, request) = browser.draft_with(&video, "", &[&x]).await;
    for _ in 0..6 {
        for name in ["PATCH", "HEAD"] {
            fake.next(name, Reaction::Answer(502, &[], json!({})));
        }
    }
    browser.push(request.clone()).await;
    let delivery = browser.wait(&post, &x, "failed").await;
    assert_eq!(
        delivery["error"],
        "Buffer has a problem at the moment (502 Bad Gateway)."
    );
    assert_eq!(fake.count("CreatePost"), 0);

    // It works later.
    fake.service().reactions.clear();
    let mut again = request;
    again["id"] = id().into();
    browser.push(again).await;
    browser.wait(&post, &x, "scheduled").await;
}

#[tokio::test]
async fn a_thread_goes_to_postiz() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    browser.connect_postiz(&fake).await;
    let bluesky = browser.channel("bluesky").await;
    let image = id();
    upload_png(&browser, &image).await;
    let (post, second) = (browser.draft("", &[&bluesky]).await, id());
    let segments = [
        json!({ "id": post, "text": "1 < 2\n\nBread & butter", "media_ids": [image] }),
        segment(&second, "More"),
    ];
    browser
        .push(save(&post, &[segment(&post, "")], &segments))
        .await;
    let mut request = publish(&post, "1 < 2\n\nBread & butter", None, &[&bluesky]);
    let at = unix_now() + 3600;
    request["at"] = at.into();
    request["deliveries"][0]["segments"] = json!([
        { "id": post, "text": "1 < 2\n\nBread & butter", "media": [{ "id": image, "alt_text": "" }] },
        { "id": second, "text": "More", "media": [] },
    ]);
    browser.push(request).await;
    browser.wait(&post, &bluesky, "scheduled").await;
    assert_eq!(fake.take(), ["POST /upload", "POST /posts"]);

    let (_, channel) = browser.rows("channel").await.remove(0);
    assert_eq!(channel["defaults"], json!({}));
    browser.unschedule(&post, &bluesky).await;
    browser.wait(&post, &bluesky, "canceled").await;
    assert_eq!(fake.take(), ["GET /posts", "DELETE /posts/post-1"]);
    assert_eq!(fake.texts(), [""; 0]);
}

#[tokio::test]
async fn postiz_gets_html_and_alt_texts() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    browser.connect_postiz(&fake).await;
    let bluesky = browser.channel("bluesky").await;
    let image = id();
    upload_png(&browser, &image).await;
    let (post, request) = browser.draft_with(&image, "A loaf", &[&bluesky]).await;
    browser.push(request).await;
    browser.wait(&post, &bluesky, "scheduled").await;
    let sent = fake.last("POST /posts");
    assert_eq!(
        (&sent["type"], &sent["shortLink"]),
        (&json!("now"), &json!(false))
    );
    assert_eq!(
        sent["posts"],
        json!([{
            "integration": { "id": "b1" },
            "value": [{
                "content": "<p>Look</p>",
                "image": [{
                    "id": "file-1", "path": "https://postiz.example.com/file-1.png", "alt": "A loaf",
                }],
            }],
            "settings": { "__type": "bluesky" },
        }])
    );

    fake.set_status("PUBLISHED");
    browser
        .send(Method::POST, "/api/deliveries/check", Body::empty())
        .await;
    let delivery = browser.wait(&post, &bluesky, "published").await;
    assert_eq!(delivery["url"], "https://example.com/post-1");
}

#[tokio::test]
async fn the_limit_of_postiz_is_only_for_new_posts() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    browser.connect_postiz(&fake).await;
    let bluesky = browser.channel("bluesky").await;
    let first = browser.draft("One", &[&bluesky]).await;
    browser
        .push(publish(&first, "One", None, &[&bluesky]))
        .await;
    browser.wait(&first, &bluesky, "scheduled").await;
    fake.take();
    for reaction in [
        Some(Reaction::Answer(429, &[("retry-after", "600")], json!({}))),
        None,
    ] {
        fake.service()
            .reactions
            .extend(reaction.map(|reaction| ("POST /posts", reaction)));
        let post = browser.draft("Two", &[&bluesky]).await;
        browser.push(publish(&post, "Two", None, &[&bluesky])).await;
        let delivery = browser.wait(&post, &bluesky, "failed").await;
        assert!(delivery["retry_at"].as_i64().unwrap() > unix_now() + 500);
    }
    assert_eq!(fake.take(), ["POST /posts"]);
    fake.set_status("PUBLISHED");
    browser
        .send(Method::POST, "/api/deliveries/check", Body::empty())
        .await;
    browser.wait(&first, &bluesky, "published").await;
}

#[tokio::test]
async fn postiz_looks_things_up_for_the_settings() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    browser.connect_postiz(&fake).await;
    let bluesky = browser.channel("bluesky").await;
    let look_up = async |tool: &str| {
        let body = json!({ "tool": tool, "data": { "subreddit": "bread" } }).to_string();
        let path = format!("/api/channels/{bluesky}/lookup");
        browser.send(Method::POST, &path, body).await
    };
    let found = json_body(&mut look_up("flairs").await).await;
    assert_eq!(found, json!({ "output": { "subreddit": "bread" } }));
    assert_eq!(
        look_up("deleteEverything").await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(fake.take(), ["POST /integration-trigger/b1"]);
}

#[tokio::test]
async fn nothing_is_asked_while_nobody_needs_it() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    browser.connect("buffer", json!({ "api_key": KEY })).await;
    let publisher = server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Look", &[&x]).await;
    browser.push(publish(&post, "Look", None, &[&x])).await;
    browser.wait(&post, &x, "scheduled").await;
    fake.take();
    // It is time to ask what became of the post, but no browser is there to show it.
    server
        .sql("UPDATE delivery SET check_at = 0 RETURNING 1")
        .await;
    server.app.publisher.wake();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(fake.take(), [""; 0]);
    assert!(publisher.now_or_never().is_none(), "the publisher ended");
    // Then somebody opens Piggy.
    fake.set_status("sent");
    let _events = browser.events().await;
    browser.wait(&post, &x, "published").await;
    assert_eq!(fake.take(), ["Statuses"]);
}

#[tokio::test]
async fn a_login_has_a_limit_for_each_request_and_one_for_all() {
    let seconds = Duration::from_secs_f32;
    for (answer, all, expected) in [(0.5, 20.0, 1.0..10.0), (20.0, 2.0, 2.0..4.0)] {
        let fake = Fake::start().await;
        let server = Server::with_services(services::Options {
            login_answer_timeout: seconds(answer),
            login_timeout: seconds(all),
            ..fake.options()
        });
        let browser = Browser::first(&server).await;
        // Postiz can be at two addresses.
        let mut silent = Vec::new();
        for _ in 0..2 {
            let (never, ready) = oneshot::channel();
            silent.push(never);
            fake.next("GET ", Reaction::Wait(ready));
        }
        let start = Instant::now();
        let body = json!({ "url": fake.url.as_str(), "api_key": KEY });
        let response = browser.connect("postiz", body).await;
        assert_eq!(error(response).await, "Postiz did not answer in time.");
        let time = start.elapsed().as_secs_f32();
        assert!(expected.contains(&time), "{time}");
    }
}
