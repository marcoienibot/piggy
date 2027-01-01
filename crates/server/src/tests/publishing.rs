//! What must not go wrong between "Publish" and a post that is online. Buffer is a fake one here.

use tokio::{sync::oneshot, task::JoinHandle};

use super::{
    fake::{Fake, Reaction, works},
    media::upload_png,
    sync::{Browser, delete, id, save, segment, with_id},
    *,
};
use crate::{auth::lock, publisher, time::unix_now};
use piggy_rules::Service;

pub const UNSURE: &str = "Buffer has a post with this text or at this time, but Piggy cannot tell whether it is this one. Look in the schedule of Buffer and on the channel, and then say here what you found.";
/// The channels of the fake Buffer.
const PLATFORMS: [&str; 3] = ["twitter", "linkedin", "mastodon"];

impl Server {
    /// Starts what sends the posts, which only `serve` does by itself.
    pub fn publisher(&self) -> JoinHandle<()> {
        tokio::spawn(publisher::run(self.app.clone()))
    }
}

impl Browser<'_> {
    /// Waits until a delivery is in this state, and returns it.
    pub async fn wait(&self, post: &str, channel: &str, state: &str) -> Value {
        self.wait_until(post, channel, |delivery| delivery["state"] == state)
            .await
    }

    /// Waits until Piggy knows whether a scheduled delivery can be taken back, and returns the error.
    async fn wait_for_refusal(&self, post: &str, channel: &str) -> Value {
        let is_refused = |delivery: &Value| delivery["canceling"] == false;
        let mut delivery = self.wait_until(post, channel, is_refused).await;
        assert_eq!(delivery["state"], "scheduled");
        delivery["error"].take()
    }

    pub async fn wait_until(
        &self,
        post: &str,
        channel: &str,
        is_it: impl Fn(&Value) -> bool,
    ) -> Value {
        let mut last = None;
        for _ in 0..2_000 {
            last = self.delivery(post, channel).await;
            if let Some(delivery) = last.take_if(|delivery| is_it(delivery)) {
                return delivery;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("still waiting: {last:?}");
    }

    pub async fn delivery(&self, post: &str, channel: &str) -> Option<Value> {
        let deliveries = self.rows("delivery").await.into_iter();
        let mut deliveries = deliveries.map(|(_, data)| data);
        deliveries.find(|data| data["post"] == post && data["channel"] == channel)
    }

    /// The ids and the data.
    pub async fn rows(&self, entity: &str) -> Vec<(String, Value)> {
        let rows = self.pull(0, false).await.0.into_iter();
        let rows = rows.filter(|row| row["entity"] == entity && !row["data"].is_null());
        rows.map(|mut row| (row["id"].as_str().unwrap().into(), row["data"].take()))
            .collect()
    }

    /// The id of a channel.
    pub async fn channel(&self, platform: &str) -> String {
        let mut channels = self.rows("channel").await.into_iter();
        channels
            .find(|(_, data)| data["platform"] == platform)
            .unwrap()
            .0
    }

    pub async fn slots(&self, channel: &str) -> Value {
        let mut channels = self.rows("channel").await.into_iter();
        let (_, mut data) = channels.find(|(id, _)| id == channel).unwrap();
        data["slots"].take()
    }

    /// Saves a post for some channels, and returns its id.
    pub async fn draft(&self, text: &str, channels: &[&str]) -> String {
        let post = id();
        let add = with_id(
            json!({ "type": "save_channels", "post": post, "add": channels, "remove": [] }),
        );
        let answer = self
            .push_all(&[save(&post, &[], &[segment(&post, text)]), add])
            .await;
        assert_eq!(answer["results"][1]["error"], Value::Null);
        post
    }

    /// What wakes the browser, until it is dropped.
    pub async fn events(&self) -> Response<Body> {
        let path = "/api/sync/events";
        self.send(Method::GET, path, Body::empty()).await
    }

    /// Asks the services what became of the posts.
    pub async fn check(&self) -> Response<Body> {
        self.send(Method::POST, "/api/deliveries/check", Body::empty())
            .await
    }

    /// Takes back what the browser shows now, and returns the error.
    pub async fn unschedule(&self, post: &str, channel: &str) -> Value {
        let delivery = self.delivery(post, channel).await.unwrap();
        let seen = json!({ "channel": channel, "request": delivery["request"] });
        let mutation = json!({ "type": "unschedule", "post": post, "deliveries": [seen] });
        self.push(with_id(mutation)).await.0
    }

    /// Asks for another time for what the browser shows now.
    pub async fn new_time(&self, post: &str, channels: &[&str], at: i64) -> Value {
        let mut seen = Vec::new();
        for channel in channels {
            let delivery = self.delivery(post, channel).await.unwrap();
            seen.push(json!({ "channel": channel, "request": delivery["request"] }));
        }
        with_id(json!({
            "type": "reschedule", "post": post, "at": at, "requested_at": unix_now() * 1000,
            "deliveries": seen,
        }))
    }

    /// Says what the user found at the service, and returns the error.
    pub async fn resolve(&self, post: &str, channel: &str, published: bool) -> Value {
        let delivery = self.delivery(post, channel).await.unwrap();
        let mutation = json!({
            "type": "resolve_delivery", "post": post, "channel": channel,
            "request": delivery["request"], "published": published,
        });
        self.push(with_id(mutation)).await.0
    }

    pub async fn retry(&self, post: &str, text: &str, channel: &str) -> Value {
        self.push(publish(post, text, None, &[channel])).await.0
    }
}

/// Publishes a post with one text to channels, the way the web app does.
pub fn publish(post: &str, text: &str, at: Option<i64>, channels: &[&str]) -> Value {
    let deliveries = channels.iter().map(|channel| {
        json!({
            "channel": channel, "settings": {}, "reminder": false,
            "segments": [{ "id": post, "text": text, "media": [] }],
        })
    });
    with_id(json!({
        "type": "publish", "post": post, "at": at, "requested_at": unix_now() * 1000,
        "deliveries": deliveries.collect::<Vec<_>>(),
    }))
}

pub fn later() -> Option<i64> {
    Some(unix_now() + 3600)
}

/// A server with Buffer, and nothing that sends posts yet.
pub async fn connect<'a>(server: &'a Server, fake: &Fake) -> Browser<'a> {
    let browser = Browser::first(server).await;
    let body = json!({ "api_key": fake::KEY }).to_string();
    let response = browser
        .send(Method::PUT, "/api/connections/buffer", body)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(fake.take(), ["Account", "Channels"]);
    browser
}

/// A crash: the publisher stops wherever it is.
pub async fn kill(publisher: JoinHandle<()>) {
    publisher.abort();
    let _ = publisher.await;
}

#[tokio::test]
async fn publishing_to_three_channels_costs_four_requests() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let mut channels = Vec::new();
    for platform in PLATFORMS {
        channels.push(browser.channel(platform).await);
    }
    let channels: Vec<&str> = channels.iter().map(|id| &**id).collect();

    let post = browser.draft("Fresh bread", &channels).await;
    let at = later();
    let answer = browser
        .push_all(&[publish(&post, "Fresh bread", at, &channels)])
        .await;
    assert_eq!(answer["results"][0]["error"], Value::Null);
    // The answer has the deliveries, so that no browser shows the post as a draft in the meantime.
    let entities: Vec<&Value> = answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| &row["entity"])
        .collect();
    assert_eq!(entities, ["post", "delivery", "delivery", "delivery"]);
    for channel in &channels {
        let delivery = browser.wait(&post, channel, "scheduled").await;
        assert_eq!(
            (&delivery["due_at"], &delivery["error"]),
            (&json!(at), &Value::Null)
        );
        assert!(delivery["remote_id"].is_string());
    }
    assert_eq!(
        fake.last("CreatePost")["variables"]["input"],
        json!({
            "channelId": "m1", "schedulingType": "automatic", "text": "Fresh bread", "assets": [],
            "mode": "customScheduled", "dueAt": crate::time::to_iso(at.unwrap()),
        })
    );
    let (_, channel) = browser.rows("channel").await.remove(0);
    assert_eq!(channel["slots"], json!({ "limit": 10, "used": 1 }));

    // The time comes. One request asks about all of them.
    fake.set_status("sent");
    server
        .sql("UPDATE delivery SET due_at = unixepoch() - 60, check_at = unixepoch() RETURNING 1")
        .await;
    let _events = browser.events().await;
    for channel in &channels {
        let delivery = browser.wait(&post, channel, "published").await;
        assert!(
            delivery["url"]
                .as_str()
                .unwrap()
                .starts_with("https://example.com/post-")
        );
    }
    assert_eq!(
        fake.take(),
        ["CreatePost", "CreatePost", "CreatePost", "Statuses"]
    );

    // Nothing is left to ask.
    browser.catch_up().await;
    assert_eq!(browser.check().await.status(), StatusCode::NO_CONTENT);
    assert_eq!(fake.take(), [""; 0]);
}

#[tokio::test]
async fn a_post_that_arrived_without_an_answer_is_found_and_not_sent_again() {
    for (reaction, answer_timeout) in [(Reaction::Lost, 10_000), (Reaction::Silent, 1_000)] {
        let fake = Fake::start().await;
        let server = Server::with_services(services::Options {
            answer_timeout: Duration::from_millis(answer_timeout),
            ..fake.options()
        });
        let browser = connect(&server, &fake).await;
        server.publisher();
        let x = browser.channel("twitter").await;
        let post = browser.draft("Fresh bread", &[&x]).await;
        fake.next("CreatePost", reaction);
        browser
            .push(publish(&post, "Fresh bread", None, &[&x]))
            .await;
        assert_eq!(
            browser.wait(&post, &x, "scheduled").await["error"],
            Value::Null
        );
        assert_eq!(fake.take(), ["CreatePost", "CreatedPosts"]);
        assert_eq!(fake.texts(), ["Fresh bread"]);
    }
}

#[tokio::test]
async fn a_retry_looks_for_the_first_attempt() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    let problem = || Reaction::Answer(503, &[], json!({}));

    // It did not arrive, so it is sent again, after another look.
    fake.next("CreatePost", problem());
    browser
        .push(publish(&post, "Fresh bread", None, &[&x]))
        .await;
    let error = browser.wait(&post, &x, "failed").await["error"].take();
    assert_eq!(
        error,
        "The post is not in Buffer, so it was not published. You can publish it again."
    );
    assert_eq!(fake.take(), ["CreatePost", "CreatedPosts"]);
    assert_eq!(browser.retry(&post, "Fresh bread", &x).await, Value::Null);
    browser.wait(&post, &x, "scheduled").await;
    assert_eq!(fake.take(), ["CreatedPosts", "CreatePost"]);

    // It arrives late, after Piggy looked for it.
    let post = browser.draft("Fresh cake", &[&x]).await;
    fake.next("CreatePost", problem());
    browser
        .push(publish(&post, "Fresh cake", None, &[&x]))
        .await;
    browser.wait(&post, &x, "failed").await;
    let late = fake::Post {
        id: "late".into(),
        text: "Fresh cake".into(),
        ..fake.service().posts[0].clone()
    };
    fake.service().posts.push(late);
    fake.take();
    browser.retry(&post, "Fresh cake", &x).await;
    let error = browser.wait(&post, &x, "scheduled").await["error"].take();
    assert_eq!(
        error,
        "The post had arrived at Buffer the first time, so it was not sent again."
    );
    assert_eq!(fake.take(), ["CreatedPosts"]);
}

#[tokio::test]
async fn a_post_that_cannot_be_told_apart_is_left_to_the_user() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    // Another app scheduled the same text.
    fake.next("CreatePost", Reaction::Lost);
    let twin = fake::Post::new("twin", "x1", "Fresh bread", None, "sending");
    fake.service().posts.push(twin);
    browser
        .push(publish(&post, "Fresh bread", None, &[&x]))
        .await;
    let looked = |delivery: &Value| {
        let error = delivery["error"].as_str().unwrap_or_default();
        error.contains("Look in the schedule")
    };
    assert_eq!(browser.wait_until(&post, &x, looked).await["error"], UNSURE);
    assert!(browser.retry(&post, "Fresh bread", &x).await.is_string());

    assert_eq!(browser.resolve(&post, &x, true).await, Value::Null);
    browser.wait(&post, &x, "published").await;
    assert_eq!(
        browser.resolve(&post, &x, false).await,
        "Piggy knows by now what became of this post."
    );
    assert_eq!(fake.count("CreatePost"), 1);
}

/// Every state that a stop, a crash or a backup can leave behind.
#[tokio::test]
async fn a_restart_goes_on_in_every_state() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let x = browser.channel("twitter").await;
    let states = [
        "pending",
        "submitting",
        "scheduled",
        "published",
        "failed",
        "unknown",
        "canceled",
    ];
    let mut posts = Vec::new();
    let start = later().unwrap();
    for (at, state) in (start..).step_by(600).zip(states) {
        let post = browser.draft(state, &[&x]).await;
        browser.push(publish(&post, state, Some(at), &[&x])).await;
        posts.push(post);
    }
    // Two arrived before the crash. Of the others that were on their way, nobody knows.
    server
        .sql(
            "UPDATE delivery SET state = content ->> '$.segments[0].text', submitted_at = unixepoch(),
                remote_id = iif(content ->> '$.segments[0].text' = 'scheduled', 'post-1', NULL),
                check_at = iif(content ->> '$.segments[0].text' = 'unknown', unixepoch(), NULL)
             RETURNING 1",
        )
        .await;
    for (id, text, due_at) in [
        ("post-1", "scheduled", start + 1200),
        ("post-2", "submitting", start + 600),
    ] {
        let post = fake::Post::new(id, "x1", text, Some(due_at), "scheduled");
        fake.service().posts.push(post);
    }
    let cookie = browser.cookie.clone();
    let server = server.restart_with(fake.options());
    let browser = server.browser(&cookie);
    let publisher = server.publisher();
    for (post, state) in posts.iter().zip([
        "scheduled",
        "scheduled",
        "scheduled",
        "published",
        "failed",
        "failed",
        "canceled",
    ]) {
        browser.wait(post, &x, state).await;
    }
    assert_eq!(fake.count("CreatePost"), 1);
    assert_eq!(fake.texts(), ["scheduled", "submitting", "pending"]);

    // Nothing starts again.
    fake.take();
    kill(publisher).await;
    let server = server.restart_with(fake.options());
    server.publisher();
    server.browser(&cookie).catch_up().await;
    assert_eq!(fake.take(), [""; 0]);
}

#[tokio::test]
async fn a_stop_lets_a_request_finish_and_starts_no_other() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let publisher = server.publisher();
    let (x, l) = (
        browser.channel("twitter").await,
        browser.channel("linkedin").await,
    );
    let post = browser.draft("Fresh bread", &[&x, &l]).await;
    let (go_on, ready) = oneshot::channel();
    fake.next("CreatePost", Reaction::Wait(ready));
    browser
        .push(publish(&post, "Fresh bread", None, &[&x, &l]))
        .await;
    browser.wait(&post, &x, "submitting").await;
    server.app.publisher.stop();
    tokio::task::yield_now().await;
    go_on.send(None).unwrap();
    publisher.await.unwrap();
    browser.wait(&post, &x, "scheduled").await;
    browser.wait(&post, &l, "pending").await;
    assert_eq!(fake.take(), ["CreatePost"]);
}

#[tokio::test]
async fn two_devices_publish_at_once() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let laptop = connect(&server, &fake).await;
    let phone = Browser::sign_in(&server).await;
    server.publisher();
    let x = laptop.channel("twitter").await;
    let post = laptop.draft("Fresh bread", &[&x]).await;
    let ((first, _), (second, _)) = tokio::join!(
        laptop.push(publish(&post, "Fresh bread", later(), &[&x])),
        phone.push(publish(&post, "Fresh bread", None, &[&x])),
    );
    let refused = "The post is already scheduled on X, so it was not scheduled there again.";
    assert!(
        [(&first, &second), (&second, &first)].contains(&(&Value::Null, &json!(refused))),
        "{first} {second}"
    );
    laptop.wait(&post, &x, "scheduled").await;
    phone.push(publish(&post, "Fresh bread", None, &[&x])).await;
    phone.catch_up().await;
    assert_eq!(fake.count("CreatePost"), 1);
}

#[tokio::test]
async fn the_same_request_to_publish_counts_once() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    let request = publish(&post, "Fresh bread", later(), &[&x]);
    browser.push_all(&[request.clone(), request.clone()]).await;
    browser.wait(&post, &x, "scheduled").await;
    browser.unschedule(&post, &x).await;
    browser.wait(&post, &x, "canceled").await;
    // The browser never got the answer, and sends it again much later.
    assert_eq!(browser.push(request).await.0, Value::Null);
    browser.catch_up().await;
    browser.wait(&post, &x, "canceled").await;
    assert_eq!(fake.count("CreatePost"), 1);
}

#[tokio::test]
async fn only_what_the_user_saw_is_published() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let laptop = connect(&server, &fake).await;
    let phone = Browser::sign_in(&server).await;
    server.publisher();
    let x = laptop.channel("twitter").await;
    let changed =
        "This post was changed on another device. Look at it again before you publish it.";

    let post = laptop.draft("Fresh bread", &[&x]).await;
    phone
        .push(save(
            &post,
            &[segment(&post, "Fresh bread")],
            &[segment(&post, "Fresh cake")],
        ))
        .await;
    laptop
        .push(publish(&post, "Fresh bread", None, &[&x]))
        .await;
    assert_eq!(laptop.wait(&post, &x, "failed").await["error"], changed);

    // Also what is not a text.
    let variant = |settings: Value| {
        with_id(
            json!({ "type": "save_settings", "post": post, "channel": x, "settings": settings }),
        )
    };
    phone
        .push(variant(json!({ "retweet": { "id": "20" } })))
        .await;
    laptop.push(publish(&post, "Fresh cake", None, &[&x])).await;
    assert_eq!(laptop.wait(&post, &x, "failed").await["error"], changed);
    let mut seen = publish(&post, "Fresh cake", None, &[&x]);
    seen["deliveries"][0]["reminder"] = true.into();
    laptop.push(seen).await;
    assert_eq!(laptop.wait(&post, &x, "failed").await["error"], changed);

    phone.push(variant(json!({ "retweet": null }))).await;
    let deselect =
        with_id(json!({ "type": "save_channels", "post": post, "add": [], "remove": [x] }));
    phone.push(deselect).await;
    let before = laptop.delivery(&post, &x).await;
    let (error, _) = laptop.push(publish(&post, "Fresh cake", None, &[&x])).await;
    let left_out = "The post was not published on X, because this channel was taken out of it on another device.";
    assert_eq!(error, left_out);
    assert_eq!(laptop.delivery(&post, &x).await, before);
    assert_eq!(fake.take(), [""; 0]);
}

#[tokio::test]
async fn what_breaks_the_rules_is_not_sent() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let long = "a".repeat(281);
    let post = browser.draft(&long, &[&x]).await;
    browser.push(publish(&post, &long, None, &[&x])).await;
    let delivery = browser.wait(&post, &x, "failed").await;
    assert!(
        delivery["error"].as_str().unwrap().contains("280"),
        "{delivery}"
    );
    assert_eq!(fake.take(), [""; 0]);
}

#[tokio::test]
async fn unscheduling_works_until_a_minute_before() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let too_late = "The post is going out on X already, so it cannot be stopped any more.";

    let post = browser.draft("Fresh bread", &[&x]).await;
    browser
        .push(publish(&post, "Fresh bread", later(), &[&x]))
        .await;
    browser.wait(&post, &x, "scheduled").await;
    // A scheduled post cannot disappear by accident.
    assert_eq!(
        browser
            .push(delete(&post, &[segment(&post, "Fresh bread")]))
            .await
            .0,
        "This post is scheduled, so it was not deleted. Unschedule it first."
    );
    assert_eq!(browser.unschedule(&post, &x).await, Value::Null);
    browser.wait(&post, &x, "canceled").await;
    assert_eq!(fake.take(), ["CreatePost", "Statuses", "DeletePost"]);
    assert_eq!(fake.texts(), [""; 0]);

    // A post that was taken back can go out again, but not be stopped in the last minute.
    browser
        .push(publish(&post, "Fresh bread", Some(unix_now() + 30), &[&x]))
        .await;
    browser.wait(&post, &x, "scheduled").await;
    assert_eq!(browser.unschedule(&post, &x).await, too_late);
    assert_eq!(fake.take(), ["CreatePost"]);

    // Buffer began to publish it earlier than it should.
    let post = browser.draft("Fresh cake", &[&x]).await;
    browser
        .push(publish(&post, "Fresh cake", later(), &[&x]))
        .await;
    browser.wait(&post, &x, "scheduled").await;
    fake.set_status("sending");
    browser.unschedule(&post, &x).await;
    let error = browser.wait_for_refusal(&post, &x).await;
    assert_eq!(
        error,
        "Buffer was publishing this already, so it could not be stopped."
    );
    assert_eq!(fake.count("DeletePost"), 0);
}

#[tokio::test]
async fn unscheduling_while_the_post_is_being_sent() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    let (go_on, ready) = oneshot::channel();
    fake.next("CreatePost", Reaction::Wait(ready));
    browser
        .push(publish(&post, "Fresh bread", later(), &[&x]))
        .await;
    browser.wait(&post, &x, "submitting").await;
    assert_eq!(browser.unschedule(&post, &x).await, Value::Null);
    assert_eq!(
        browser.wait(&post, &x, "submitting").await["canceling"],
        true
    );
    go_on.send(None).unwrap();
    browser.wait(&post, &x, "canceled").await;
    assert_eq!(fake.texts(), [""; 0]);

    // This one goes out at once.
    let (go_on, ready) = oneshot::channel();
    fake.next("CreatePost", Reaction::Wait(ready));
    browser
        .push(publish(&post, "Fresh bread", None, &[&x]))
        .await;
    browser.wait(&post, &x, "submitting").await;
    assert_eq!(
        browser.unschedule(&post, &x).await,
        "The post is going out on X already, so it cannot be stopped any more."
    );
    go_on.send(None).unwrap();
    browser.wait(&post, &x, "scheduled").await;
}

#[tokio::test]
async fn a_post_stays_scheduled_if_it_cannot_be_taken_back() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    browser
        .push(publish(&post, "Fresh bread", later(), &[&x]))
        .await;
    browser.wait(&post, &x, "scheduled").await;
    fake.take();

    fake.next("Statuses", Reaction::Answer(503, &[], json!({})));
    browser.unschedule(&post, &x).await;
    let error = browser.wait_for_refusal(&post, &x).await;
    let error = error.as_str().unwrap();
    assert!(
        error.starts_with("This is still scheduled, because it could not be taken back. "),
        "{error}"
    );
    assert_eq!(fake.take(), ["Statuses"]);

    // The deletion works, but its answer gets lost.
    fake.next("DeletePost", Reaction::Lost);
    browser.unschedule(&post, &x).await;
    browser.wait(&post, &x, "canceled").await;
    assert_eq!(fake.take(), ["Statuses", "DeletePost", "Statuses"]);
}

#[tokio::test]
async fn a_deletion_without_an_answer_is_looked_at_again() {
    const DOWN: Reaction = Reaction::Answer(503, &[], Value::Null);
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    let schedule = async || {
        let request = publish(&post, "Fresh bread", later(), &[&x]);
        browser.push(request).await;
        browser.wait(&post, &x, "scheduled").await;
        fake.take();
    };

    // It did not answer a week ago, and nobody asked since.
    let silence = (Service::Buffer.into(), unix_now() - 7 * 24 * 60 * 60);
    lock(&server.app.publisher.silent_since).extend([silence]);
    for (deletion, requests) in [
        (Reaction::Lost, vec!["Statuses"]),
        (DOWN, vec!["Statuses", "Statuses", "DeletePost"]),
    ] {
        schedule().await;
        fake.next("Statuses", works());
        fake.next("DeletePost", deletion);
        fake.next("Statuses", DOWN);
        browser.unschedule(&post, &x).await;
        let delivery = browser.wait(&post, &x, "unknown").await;
        assert_eq!(delivery["canceling"], true);
        assert_eq!(
            delivery["error"],
            "Piggy could not find out whether the post is still in Buffer. Buffer has a problem at the moment (503 Service Unavailable)."
        );
        let wait = delivery["check_at"].as_i64().unwrap() - unix_now();
        assert!((50..=60).contains(&wait), "{wait}");
        assert_eq!(fake.take(), ["Statuses", "DeletePost", "Statuses"]);

        fake.next("Statuses", DOWN);
        browser.check().await;
        let again = browser.wait(&post, &x, "unknown").await;
        assert_eq!(again["error"], delivery["error"]);
        assert_eq!(fake.take(), ["Statuses"]);

        browser.check().await;
        browser.wait(&post, &x, "canceled").await;
        assert_eq!(fake.take(), requests);
        assert_eq!(fake.texts(), [""; 0]);
    }

    // Piggy does not try forever.
    schedule().await;
    fake.next("DeletePost", DOWN);
    fake.next("DeletePost", DOWN);
    browser.unschedule(&post, &x).await;
    assert_eq!(
        browser.wait_for_refusal(&post, &x).await,
        "This is still scheduled, because it could not be taken back. Buffer has a problem at the moment (503 Service Unavailable)."
    );
    assert_eq!(
        fake.take(),
        [
            "Statuses",
            "DeletePost",
            "Statuses",
            "DeletePost",
            "Statuses"
        ]
    );
}

#[tokio::test]
async fn one_channel_fails_while_the_others_succeed() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let (x, l) = (
        browser.channel("twitter").await,
        browser.channel("linkedin").await,
    );
    let post = browser.draft("Fresh bread", &[&x, &l]).await;
    let refusal = json!({ "data": { "createPost": {
        "__typename": "InvalidInputError", "message": "You posted this already",
    } } });
    fake.next("CreatePost", Reaction::Answer(200, &[], refusal));
    browser
        .push(publish(&post, "Fresh bread", None, &[&x, &l]))
        .await;
    // They are sent in the order of their ids, which nobody has to know.
    while browser.delivery(&post, &l).await.unwrap()["state"] == "pending"
        || browser.delivery(&post, &x).await.unwrap()["state"] == "pending"
    {
        tokio::task::yield_now().await;
    }
    let failed = match browser.delivery(&post, &x).await.unwrap()["state"].as_str() {
        Some("failed") => &x,
        _ => &l,
    };
    let ok = if *failed == x { &l } else { &x };
    browser.wait(&post, ok, "scheduled").await;
    let delivery = browser.wait(&post, failed, "failed").await;
    assert_eq!(
        delivery["error"],
        "Buffer refused this: You posted this already"
    );

    // Trying all of them again only sends the one that failed.
    let (error, _) = browser
        .push(publish(&post, "Fresh bread", None, &[&x, &l]))
        .await;
    assert!(
        error
            .as_str()
            .unwrap()
            .starts_with("The post is already scheduled on ")
    );
    browser.wait(&post, failed, "scheduled").await;
    assert_eq!(fake.take(), ["CreatePost"; 3]);
    assert_eq!(fake.texts(), ["Fresh bread"; 2]);
}

#[tokio::test]
async fn a_rate_limit_stops_everything_that_would_break_it() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let (x, l) = (
        browser.channel("twitter").await,
        browser.channel("linkedin").await,
    );
    let limit = || Reaction::Answer(429, &[("retry-after", "120")], json!({}));

    let post = browser.draft("Fresh bread", &[&x, &l]).await;
    fake.next("CreatePost", limit());
    browser
        .push(publish(&post, "Fresh bread", None, &[&x, &l]))
        .await;
    for channel in [&x, &l] {
        let delivery = browser.wait(&post, channel, "failed").await;
        let wait = delivery["retry_at"].as_i64().unwrap() - unix_now();
        assert!((110..=120).contains(&wait), "{delivery}");
        assert_eq!(
            delivery["error"],
            "Buffer takes no more requests for now, because there were too many."
        );
    }
    assert_eq!(fake.take(), ["CreatePost"]);
}

#[tokio::test]
async fn a_refusal_only_forgets_the_upload_at_that_service() {
    let buffer = Fake::start().await;
    let postiz = Fake::start().await;
    let server = Server::with_services(buffer.options());
    let browser = connect(&server, &buffer).await;
    browser.connect_postiz(&postiz).await;
    let x = browser.channel("twitter").await;
    let bluesky = browser.channel("bluesky").await;
    let image = id();
    upload_png(&browser, &image).await;
    let send = async |channel: &str, state: &str| {
        let (post, request) = browser.draft_with(&image, "", &[channel]).await;
        assert_eq!(browser.push(request).await.0, Value::Null);
        browser.wait(&post, channel, state).await;
    };
    send(&x, "scheduled").await;
    send(&bluesky, "scheduled").await;
    assert_eq!(buffer.take(), ["POST /uploads", "CreatePost"]);
    assert_eq!(postiz.take(), ["POST /upload", "POST /posts"]);

    buffer.service().files.clear();
    send(&x, "failed").await;
    send(&x, "scheduled").await;
    send(&bluesky, "scheduled").await;
    assert_eq!(buffer.take(), ["CreatePost", "POST /uploads", "CreatePost"]);
    assert_eq!(postiz.take(), ["POST /posts"]);

    postiz.next("POST /posts", Reaction::Answer(400, &[], json!({})));
    send(&bluesky, "failed").await;
    send(&bluesky, "scheduled").await;
    send(&x, "scheduled").await;
    assert_eq!(
        postiz.take(),
        ["POST /posts", "POST /upload", "POST /posts"]
    );
    assert_eq!(buffer.take(), ["CreatePost"]);
}

#[tokio::test]
async fn an_upload_that_is_refused_leaves_the_post_unsent() {
    for (reaction, error) in [
        (
            Reaction::Answer(429, &[("retry-after", "30")], json!({})),
            "Buffer takes no more requests for now, because there were too many.",
        ),
        (
            Reaction::Answer(
                403,
                &[],
                json!({ "error": "insufficient_scope", "requiredScopes": ["assets:write"] }),
            ),
            "The API key lacks a permission. Create a new key in Buffer with account:read, posts:read, posts:write and assets:write, and enter it in the settings of Piggy.",
        ),
    ] {
        let fake = Fake::start().await;
        let server = Server::with_services(fake.options());
        let browser = connect(&server, &fake).await;
        server.publisher();
        let x = browser.channel("twitter").await;
        let (post, image) = (browser.draft("Fresh bread", &[&x]).await, id());
        upload_png(&browser, &image).await;
        let with_image = json!({ "id": post, "text": "Fresh bread", "media_ids": [image] });
        browser
            .push(save(&post, &[segment(&post, "Fresh bread")], &[with_image]))
            .await;
        let request = || {
            let mut request = publish(&post, "Fresh bread", None, &[&x]);
            request["deliveries"][0]["segments"][0]["media"] =
                json!([{ "id": image, "alt_text": "" }]);
            request
        };
        fake.next("POST /uploads", reaction);
        browser.push(request()).await;
        assert_eq!(browser.wait(&post, &x, "failed").await["error"], error);
        assert_eq!(fake.take(), ["POST /uploads"]);

        browser.push(request()).await;
        browser.wait(&post, &x, "scheduled").await;
        assert_eq!(fake.take(), ["POST /uploads", "CreatePost"]);
    }
}

#[tokio::test]
async fn nothing_goes_out_later_than_the_user_wanted() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let x = browser.channel("twitter").await;
    let late = "You wanted to publish this a while ago, but Piggy could not do it then. Publish it again if you still want to.";
    let missed =
        "The time that you chose has passed, and Piggy could not publish the post in time.";

    // An offline phone, whose clock is wrong.
    let post = browser.draft("Fresh bread", &[&x]).await;
    let push = async |minutes: i64| {
        let mut request = publish(&post, "Fresh bread", None, &[&x]);
        let clock = 1_000_000_000_000_i64;
        request["requested_at"] = clock.into();
        let body = json!({ "mutations": [request], "now": clock + minutes * 60 * 1000 });
        let response = browser
            .send(Method::POST, "/api/sync/push", body.to_string())
            .await;
        assert_eq!(response.status(), StatusCode::OK);
    };
    push(16).await;
    assert_eq!(browser.wait(&post, &x, "failed").await["error"], late);
    push(14).await;
    browser.wait(&post, &x, "pending").await;
    // Piggy was not running for a while.
    server
        .sql("UPDATE delivery SET requested_at = requested_at - 120 RETURNING 1")
        .await;
    let publisher = server.publisher();
    assert_eq!(browser.wait(&post, &x, "failed").await["error"], late);
    kill(publisher).await;

    let past = Some(unix_now() - 1);
    browser
        .push(publish(&post, "Fresh bread", past, &[&x]))
        .await;
    assert_eq!(browser.wait(&post, &x, "failed").await["error"], missed);
    browser
        .push(publish(&post, "Fresh bread", later(), &[&x]))
        .await;
    server
        .sql("UPDATE delivery SET due_at = unixepoch() - 1 RETURNING 1")
        .await;
    server.publisher();
    assert_eq!(browser.wait(&post, &x, "failed").await["error"], missed);
    assert_eq!(fake.count("CreatePost"), 0);
}

#[tokio::test]
async fn the_outcome_at_buffer_is_shown() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let mut posts = Vec::new();
    for text in ["one", "two", "three", "four"] {
        let post = browser.draft(text, &[&x]).await;
        browser.push(publish(&post, text, later(), &[&x])).await;
        browser.wait(&post, &x, "scheduled").await;
        posts.push(post);
    }
    fake.take();
    // Nothing is due, so nobody asks.
    assert_eq!(browser.check().await.status(), StatusCode::NO_CONTENT);
    assert_eq!(fake.take(), [""; 0]);

    server
        .sql("UPDATE delivery SET due_at = unixepoch() - 60 RETURNING 1")
        .await;
    let moved = unix_now() + 7200;
    {
        let mut service = fake.service();
        service.posts[0].status = "error".into();
        service.posts[1].due_at = moved;
        service.posts[2].status = "draft".into();
        service.posts.remove(3);
    }
    fake.next("Statuses", Reaction::Answer(503, &[], json!({})));
    let response = browser.check().await;
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(
        error(response).await,
        "Buffer has a problem at the moment (503 Service Unavailable)."
    );
    // One is missing, which costs another request.
    fake.take();
    assert_eq!(browser.check().await.status(), StatusCode::NO_CONTENT);
    assert_eq!(fake.take(), ["Statuses"; 2]);
    let delivery = browser.wait(&posts[0], &x, "failed").await;
    assert_eq!(
        delivery["error"],
        "Buffer could not publish it: Duplicate post"
    );
    let delivery = browser.wait(&posts[1], &x, "scheduled").await;
    assert_eq!(
        (&delivery["due_at"], &delivery["error"]),
        (&json!(moved), &Value::Null)
    );
    let delivery = browser.wait(&posts[2], &x, "failed").await;
    assert_eq!(
        delivery["error"],
        "It is only a draft in Buffer now, so it will not be published."
    );
    // Somebody can have deleted it after it went out, so this is not a failure.
    browser.wait(&posts[3], &x, "unknown").await;
}

#[tokio::test]
async fn a_post_of_an_account_that_is_gone_is_not_reported_as_missing() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let (x, l) = (
        browser.channel("twitter").await,
        browser.channel("linkedin").await,
    );
    let post = browser.draft("Fresh bread", &[&x, &l]).await;
    browser
        .push(publish(&post, "Fresh bread", later(), &[&x]))
        .await;
    browser.wait(&post, &x, "scheduled").await;

    let refresh = async || {
        let path = "/api/connections/buffer/refresh";
        let response = browser.send(Method::POST, path, Body::empty()).await;
        assert_eq!(response.status(), StatusCode::OK);
    };
    // Another account has other channels.
    let channels = std::mem::take(&mut fake.service().channels);
    refresh().await;
    fake.take();
    browser
        .push(publish(&post, "Fresh bread", later(), &[&l]))
        .await;
    assert_eq!(
        browser.wait(&post, &l, "failed").await["error"],
        "This channel is not connected any more."
    );
    browser.unschedule(&post, &x).await;
    let error = browser.wait_for_refusal(&post, &x).await;
    assert_eq!(
        error,
        "This is still scheduled, because it could not be taken back. Connect the channel again, or delete the post in Buffer."
    );

    // It is back for a moment, so there is nothing to connect any more.
    fake.service().channels = channels.clone();
    refresh().await;
    let events = browser.events().await;
    browser
        .wait_until(&post, &x, |x| x["error"].is_null())
        .await;
    drop(events);
    fake.service().channels.clear();
    refresh().await;
    fake.take();
    server
        .sql("UPDATE delivery SET due_at = unixepoch() - 60 RETURNING 1")
        .await;
    browser.check().await;
    assert_eq!(
        browser.wait(&post, &x, "unknown").await["error"],
        "This channel is not connected any more, so Piggy cannot find out what became of this post. Look in the schedule of Buffer and on the channel, and then say here what you found."
    );
    assert_eq!(fake.take(), [""; 0]);

    // The same account is back.
    fake.service().channels = channels;
    refresh().await;
    fake.set_status("sent");
    browser.check().await;
    browser.wait(&post, &x, "published").await;
}

#[tokio::test]
async fn a_post_that_is_replaced_during_its_upload_goes_out_once() {
    let refusal = Reaction::Answer(400, &[], json!({ "error": "No" }));
    for outcome in [None, Some(refusal)] {
        let fake = Fake::start().await;
        let server = Server::with_services(fake.options());
        let browser = connect(&server, &fake).await;
        server.publisher();
        let (x, image) = (browser.channel("twitter").await, id());
        upload_png(&browser, &image).await;
        let (post, request) = browser.draft_with(&image, "", &[&x]).await;
        let (go_on, ready) = oneshot::channel();
        fake.next("POST /uploads", Reaction::Wait(ready));
        browser.push(request).await;
        fake.until("POST /uploads").await;

        assert_eq!(browser.unschedule(&post, &x).await, Value::Null);
        let old = json!({ "id": post, "text": "Look", "media_ids": [image] });
        browser
            .push(save(&post, &[old], &[segment(&post, "Fresh cake")]))
            .await;
        browser
            .push(publish(&post, "Fresh cake", None, &[&x]))
            .await;
        go_on.send(outcome).unwrap();
        browser.wait(&post, &x, "scheduled").await;
        assert_eq!(fake.texts(), ["Fresh cake"]);
    }
}

#[tokio::test]
async fn an_answer_about_an_older_post_does_not_count() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    browser
        .push(publish(&post, "Fresh bread", None, &[&x]))
        .await;
    browser.wait(&post, &x, "scheduled").await;
    let (go_on, ready) = oneshot::channel();
    fake.next("Statuses", Reaction::Wait(ready));
    fake.set_status("error");
    let replace = async {
        fake.until("Statuses").await;
        server
            .sql("UPDATE delivery SET request = post_id RETURNING 1")
            .await;
        go_on.send(None).unwrap();
    };
    tokio::join!(browser.check(), replace);
    assert_eq!(
        browser.delivery(&post, &x).await.unwrap()["state"],
        "scheduled"
    );
}

#[tokio::test]
async fn slots_are_right_after_the_channels_were_asked_for_again() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let mut posts = Vec::new();
    for text in ["Fresh bread", "Fresh cake"] {
        let post = browser.draft(text, &[&x]).await;
        browser.push(publish(&post, text, later(), &[&x])).await;
        browser.wait(&post, &x, "scheduled").await;
        posts.push(post);
    }
    let used = async || browser.slots(&x).await["used"].take();
    assert_eq!(used().await, 2);

    // The first one goes out. Buffer does not count it any more.
    fake.service().posts[0].status = "sent".into();
    let sql = "UPDATE delivery SET due_at = unixepoch() - 60
        WHERE content ->> '$.segments[0].text' = 'Fresh bread' RETURNING 1";
    server.sql(sql).await;
    let path = "/api/connections/buffer/refresh";
    browser.send(Method::POST, path, Body::empty()).await;
    assert_eq!(used().await, 1);
    browser.check().await;
    browser.wait(&posts[0], &x, "published").await;
    assert_eq!(used().await, 1);
    browser.unschedule(&posts[1], &x).await;
    browser.wait(&posts[1], &x, "canceled").await;
    assert_eq!(used().await, 0);
}

/// They refuse a post whose time has passed.
#[tokio::test]
async fn a_service_does_not_get_a_post_whose_upload_took_too_long() {
    for (platform, upload) in [("twitter", "POST /uploads"), ("bluesky", "POST /upload")] {
        let fake = Fake::start().await;
        let server = Server::with_services(fake.options());
        let browser = connect(&server, &fake).await;
        if platform == "bluesky" {
            browser.connect_postiz(&fake).await;
        } else {
            server.publisher();
        }
        let (channel, image) = (browser.channel(platform).await, id());
        upload_png(&browser, &image).await;
        let (post, mut request) = browser.draft_with(&image, "", &[&channel]).await;
        request["at"] = json!(later());
        let (go_on, ready) = oneshot::channel();
        fake.next(upload, Reaction::Wait(ready));
        browser.push(request).await;
        fake.until(upload).await;
        server
            .sql("UPDATE delivery SET due_at = unixepoch() - 1 RETURNING 1")
            .await;
        go_on.send(None).unwrap();
        let delivery = browser.wait(&post, &channel, "failed").await;
        assert_eq!(
            delivery["error"],
            "The time that you chose has passed, and Piggy could not publish the post in time."
        );
        assert_eq!(fake.take(), [upload]);
    }
}
