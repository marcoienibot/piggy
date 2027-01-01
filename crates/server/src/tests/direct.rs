//! Posts that Piggy publishes by itself: when they go out, and what became of them. Mastodon is a fake one here.

use std::{collections::HashMap, slice::from_ref};

use tokio::{sync::oneshot, task::JoinHandle};

use super::{
    backups::sent,
    fake::{Fake, KEY, NEW_KEY, Reaction, works},
    mastodon::{OTHER_KEY, SPAM, Toot},
    media::{MP4, upload, upload_png},
    publishing::{connect, kill, later, publish},
    sync::{Browser, id, save, segment, with_id},
    *,
};
use crate::time::{to_iso, unix_now};

const POST: &str = "POST /api/v1/statuses";
/// A look for a post asks what Piggy is called at Mastodon, and then for the latest posts.
const APP: &str = "GET /api/v1/apps/verify_credentials";
const LIST: &str = "GET /api/v1/accounts/1/statuses";
/// Whether a post is there, or what was written in it.
const TOOT: &str = "GET /api/v1/statuses/";
/// Nobody listens there.
pub const NOWHERE: &str = "http://127.0.0.1:1/";
const NOT_THERE: &str =
    "The post is not on Mastodon, so it was not published. You can publish it again.";
const MISSED: &str =
    "The time that you chose has passed, and Piggy could not publish the post in time.";

fn toot(id: &str) -> String {
    format!("GET /api/v1/statuses/{id}")
}

fn problem() -> Reaction {
    Reaction::Answer(503, &[], json!({}))
}

fn refusal() -> Reaction {
    let error = json!({ "error": "Validation failed: No" });
    Reaction::Answer(422, &[], error)
}

impl Server {
    /// Makes Piggy look for the server of an account at another address.
    pub async fn move_account(&self, address: &str) {
        let sql = format!(
            "UPDATE account SET login = json_set(login, '$.server', '{address}') RETURNING 1"
        );
        self.sql(&sql).await;
    }
}

/// A server that publishes to an account of a fake network, which is Mastodon if nothing else is said.
pub struct Setup {
    pub fake: Fake,
    pub server: Server,
    cookie: String,
    pub channel: String,
    publisher: JoinHandle<()>,
}

impl Setup {
    async fn new() -> Self {
        Self::with(|_| ()).await
    }

    async fn with(change: impl Fn(&mut services::Options)) -> Self {
        let connect =
            async |browser: &Browser<'_>, fake: &Fake| browser.connect_mastodon(fake, KEY).await;
        Self::connect(change, connect).await
    }

    /// `connect` adds an account, and returns the id of its channel.
    pub async fn connect(
        change: impl Fn(&mut services::Options),
        connect: impl AsyncFn(&Browser<'_>, &Fake) -> String,
    ) -> Self {
        let fake = Fake::start().await;
        let mut options = fake.options();
        change(&mut options);
        let server = Server::with_services(options);
        let browser = Browser::first(&server).await;
        let channel = connect(&browser, &fake).await;
        Self {
            cookie: browser.cookie,
            channel,
            publisher: server.publisher(),
            fake,
            server,
        }
    }

    pub fn browser(&self) -> Browser<'_> {
        self.server.browser(&self.cookie)
    }

    fn texts(&self) -> Vec<String> {
        let service = self.fake.service();
        let texts = service.mastodon.texts().into_iter();
        texts.map(str::to_owned).collect()
    }

    /// Publishes a post with one text, and returns its id.
    pub async fn publish(&self, text: &str, at: Option<i64>) -> String {
        let post = self.browser().draft(text, &[&self.channel]).await;
        let request = publish(&post, text, at, &[&self.channel]);
        assert_eq!(self.browser().push(request).await.0, Value::Null);
        post
    }

    /// Publishes a thread, and returns the id of the post.
    pub async fn publish_thread(&self, texts: &[&str]) -> String {
        self.publish_with(texts, json!({})).await
    }

    pub async fn publish_with(&self, texts: &[&str], settings: Value) -> String {
        let post = self.browser().draft(texts[0], &[&self.channel]).await;
        let draft = [segment(&post, texts[0])];
        self.publish_version(&post, &draft, texts, settings).await;
        post
    }

    /// Changes a post and publishes it. Returns the parts that it has now, instead of the ones that it had `before`.
    pub async fn publish_version(
        &self,
        post: &str,
        before: &[Value],
        texts: &[&str],
        settings: Value,
    ) -> Vec<Value> {
        let browser = self.browser();
        let ids: Vec<String> = texts.iter().skip(1).map(|_| id()).collect();
        let ids = [vec![post.to_owned()], ids].concat();
        let segments = ids.iter().zip(texts);
        let segments: Vec<Value> = segments.map(|(id, text)| segment(id, text)).collect();
        browser.push(save(post, before, &segments)).await;
        let choice = json!({
            "type": "save_settings", "post": post, "channel": self.channel, "settings": settings,
        });
        browser.push(with_id(choice)).await;
        let mut request = publish(post, "", None, &[&self.channel]);
        let texts = ids.iter().zip(texts);
        let texts = texts.map(|(id, text)| json!({ "id": id, "text": text, "media": [] }));
        request["deliveries"][0]["segments"] = texts.collect();
        request["deliveries"][0]["settings"] = settings;
        assert_eq!(browser.push(request).await.0, Value::Null);
        segments
    }

    /// Publishes a post with an image that is due now. During the upload, that changes by some seconds.
    async fn upload_while_time_passes(&self, due: i64) -> String {
        let (browser, image) = (self.browser(), id());
        upload_png(&browser, &image).await;
        let (post, mut request) = browser.draft_with(&image, "", &[&self.channel]).await;
        request["at"] = unix_now().into();
        let (go_on, ready) = oneshot::channel();
        self.fake.next("POST /api/v2/media", Reaction::Wait(ready));
        browser.push(request).await;
        self.fake.until("POST /api/v2/media").await;
        let sql = format!("UPDATE delivery SET due_at = due_at + {due} RETURNING 1");
        self.server.sql(&sql).await;
        go_on.send(None).unwrap();
        post
    }

    /// The posts that wait are due now.
    pub async fn make_due(&self) {
        let sql = "UPDATE delivery SET due_at = unixepoch(), check_at = unixepoch()
            WHERE state = 'pending' RETURNING 1";
        self.server.sql(sql).await;
        self.server.app.publisher.wake();
    }

    /// Sends the post that waits. It arrives, but the answer is lost, and Piggy looks for it until the sender is used.
    async fn send_without_an_answer(&self) -> oneshot::Sender<Option<Reaction>> {
        self.fake.take();
        let (go_on, ready) = oneshot::channel();
        self.fake.next(POST, Reaction::Lost);
        self.fake.next(APP, Reaction::Wait(ready));
        self.make_due().await;
        self.fake.until(APP).await;
        go_on
    }

    /// Publishes a post that was for later before, and restores a backup in which it still is. No browser says what
    /// happened since, so it goes out again when it is due.
    pub async fn publish_what_a_backup_has_for_later(self) -> Self {
        let post = self.publish("Fresh bread", later()).await;
        let backup = self.server.back_up().await;
        self.browser().unschedule(&post, &self.channel).await;
        self.wait(&post, "canceled").await;
        let browser = self.browser();
        browser.retry(&post, "Fresh bread", &self.channel).await;
        let published = self.wait(&post, "published").await;
        let requests = self.fake.count("POST");

        let setup = self.crash().await.restore(backup);
        setup.wait(&post, "pending").await;
        setup.make_due().await;
        let delivery = setup.wait(&post, "published").await;
        assert_eq!(delivery["remote_id"], published["remote_id"]);
        assert!(setup.fake.count("POST") > requests);
        setup
    }

    /// The keys that posts came with.
    fn keys(&self) -> Vec<String> {
        let service = self.fake.service();
        let requests = service.requests.iter().filter(|r| r.name == POST);
        let keys = requests.map(|request| &request.headers["idempotency-key"]);
        keys.map(|key| key.to_str().unwrap().to_owned()).collect()
    }

    pub async fn wait(&self, post: &str, state: &str) -> Value {
        self.browser().wait(post, &self.channel, state).await
    }

    pub async fn error(&self, post: &str, state: &str) -> Value {
        self.wait(post, state).await["error"].take()
    }

    /// Kills Piggy.
    pub async fn crash(self) -> Stopped {
        kill(self.publisher).await;
        Stopped {
            fake: self.fake,
            server: self.server,
            cookie: self.cookie,
            channel: self.channel,
            uptime: Duration::ZERO,
        }
    }
}

/// A Piggy that does not run.
pub struct Stopped {
    pub fake: Fake,
    pub server: Server,
    /// How long it is supposed to have been running after the next start.
    pub uptime: Duration,
    cookie: String,
    pub channel: String,
}

impl Stopped {
    /// Changes when posts are due, in seconds from now.
    pub async fn pass_time(&self, due: i64) {
        let sql = format!(
            "UPDATE delivery SET due_at = unixepoch() + {due}, check_at = unixepoch() + {due}
             WHERE due_at IS NOT NULL RETURNING 1"
        );
        self.server.sql(&sql).await;
    }

    pub fn start(self) -> Setup {
        let server = self.server.restart_with(self.fake.options());
        let server = server.since(self.uptime);
        Setup {
            publisher: server.publisher(),
            fake: self.fake,
            server,
            cookie: self.cookie,
            channel: self.channel,
        }
    }

    /// Starts again with an older database.
    pub fn restore(self, backup: PathBuf) -> Setup {
        let server = self.server.restore(backup, &self.fake);
        let server = server.since(self.uptime);
        Setup {
            publisher: server.publisher(),
            fake: self.fake,
            server,
            cookie: self.cookie,
            channel: self.channel,
        }
    }
}

#[tokio::test]
async fn a_post_goes_out_with_its_images() {
    let setup = Setup::new().await;
    let (browser, fake, channel) = (setup.browser(), &setup.fake, &setup.channel);
    let image = id();
    upload_png(&browser, &image).await;
    let (post, mut request) = browser.draft_with(&image, "A loaf", &[channel]).await;
    let settings = json!({ "visibility": "followers_only", "spoiler_text": "Food" });
    let choice =
        json!({ "type": "save_settings", "post": post, "channel": channel, "settings": settings });
    browser.push(with_id(choice)).await;
    request["deliveries"][0]["settings"] = settings;
    browser.push(request.clone()).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    assert_eq!(delivery["url"], "https://example.social/@bakery/toot-1");
    assert_eq!(delivery["remote_id"], "toot-1");
    assert!((unix_now() - delivery["published_at"].as_i64().unwrap()).abs() < 5);
    {
        let service = fake.service();
        let file = &service.requests[0];
        let body = String::from_utf8_lossy(&file.body);
        assert!(body.contains("name=\"description\"\r\n\r\nA loaf\r\n"));
        assert!(body.contains(&format!("name=\"file\"; filename=\"{image}.png\"")));
        let key = service.requests[1].headers["idempotency-key"].to_str();
        assert_eq!(
            key.unwrap(),
            format!("{}-0", request["id"].as_str().unwrap())
        );
    }
    assert_eq!(
        fake.last(POST),
        json!({
            "status": "Look", "media_ids": ["file-1"], "visibility": "private",
            "spoiler_text": "Food",
        })
    );
    // The last request is for posts that Mastodon drops without saying so.
    assert_eq!(fake.take(), ["POST /api/v2/media", POST, &toot("toot-1")]);

    // A file works for one post only.
    let (post, request) = browser.draft_with(&image, "A loaf", &[channel]).await;
    browser.push(request).await;
    setup.wait(&post, "published").await;
    assert_eq!(fake.count("POST /api/v2/media"), 1);
    assert_eq!(fake.last(POST)["media_ids"], json!(["file-2"]));
    // Only what the user chose is sent. The account has a setting for the rest.
    assert_eq!(fake.last(POST)["visibility"], Value::Null);
}

#[tokio::test]
async fn a_post_waits_until_its_video_is_converted() {
    let setup = Setup::new().await;
    let (browser, fake, channel) = (setup.browser(), &setup.fake, &setup.channel);
    let video = id();
    upload(&browser, &video, MP4).await;
    fake.service().mastodon.processing = 2;
    let (post, request) = browser.draft_with(&video, "", &[channel]).await;
    browser.push(request).await;
    setup.wait(&post, "published").await;
    let (file, status) = ("GET /api/v1/media/file-1", toot("toot-1"));
    assert_eq!(
        fake.take(),
        ["POST /api/v2/media", file, file, file, POST, &status]
    );

    fake.service().mastodon.processing = 1;
    let error = json!({ "error": "The video is broken" });
    fake.next("GET /api/v1/media", Reaction::Answer(422, &[], error));
    let (post, request) = browser.draft_with(&video, "", &[channel]).await;
    browser.push(request).await;
    assert_eq!(
        setup.error(&post, "failed").await,
        "Mastodon refused this: The video is broken"
    );
    assert_eq!(fake.count("GET /api/v1/media"), 1);
    assert_eq!(fake.count(POST), 0);
}

#[tokio::test]
async fn a_lost_answer_about_a_video_does_not_upload_it_again() {
    let setup = Setup::with(|options| options.retry_delay = 60).await;
    let (browser, fake, video) = (setup.browser(), &setup.fake, id());
    upload(&browser, &video, MP4).await;
    fake.service().mastodon.processing = 1;
    let file = "GET /api/v1/media/file-1";
    fake.next(file, problem());
    fake.next(file, Reaction::Lost);
    // A partial response means processing continues, even if its body was lost.
    fake.next(file, Reaction::Raw(206, String::new()));
    fake.next(file, problem());
    fake.next(file, Reaction::Raw(200, String::new()));
    let (post, request) = browser.draft_with(&video, "", &[&setup.channel]).await;
    browser.push(request).await;
    setup.wait(&post, "published").await;
    assert_eq!(fake.count("POST /api/v2/media"), 1);
    assert_eq!(fake.count(file), 6);
    assert_eq!(fake.count(POST), 1);
    assert_eq!(fake.last(POST)["media_ids"], json!(["file-1"]));

    // If the problem stays, give the next post its turn.
    fake.take();
    fake.service().mastodon.processing = 1;
    for _ in 0..3 {
        fake.next("GET /api/v1/media", problem());
    }
    let (post, request) = browser.draft_with(&video, "", &[&setup.channel]).await;
    browser.push(request).await;
    let has_failed = |delivery: &Value| delivery["error"].is_string();
    let delivery = browser.wait_until(&post, &setup.channel, has_failed).await;
    assert_eq!(delivery["state"], "pending");
    assert_eq!(fake.count(POST), 0);
}

#[tokio::test]
async fn a_thread_goes_out_post_by_post() {
    let setup = Setup::new().await;
    let post = setup.publish_thread(&["One", "Two", "Three"]).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    assert_eq!(delivery["url"], "https://example.social/@bakery/toot-1");
    assert_eq!(delivery["parts"], json!(["toot-1", "toot-2", "toot-3"]));
    let service = setup.fake.service();
    let requests = service.requests.iter().filter(|r| r.name == POST);
    let requests: Vec<(&Value, &str)> = requests
        .map(|request| {
            let key = request.headers["idempotency-key"].to_str().unwrap();
            (&request.json["in_reply_to_id"], &key[key.len() - 2..])
        })
        .collect();
    assert_eq!(
        requests,
        [
            (&Value::Null, "-0"),
            (&json!("toot-1"), "-1"),
            (&json!("toot-2"), "-2"),
        ]
    );
    assert_eq!(service.mastodon.texts(), ["One", "Two", "Three"]);
}

#[tokio::test]
async fn every_post_of_a_thread_has_the_settings() {
    let setup = Setup::new().await;
    let settings = json!({ "visibility": "unlisted", "spoiler_text": "Food", "sensitive": true });
    let post = setup.publish_with(&["One", "Two"], settings).await;
    setup.wait(&post, "published").await;
    let service = setup.fake.service();
    let requests = service.requests.iter().filter(|r| r.name == POST);
    let requests: Vec<&Value> = requests.map(|request| &request.json).collect();
    let first = json!({
        "status": "One", "media_ids": [], "visibility": "unlisted", "spoiler_text": "Food",
        "sensitive": true,
    });
    let mut second = first.clone();
    second["status"] = "Two".into();
    second["in_reply_to_id"] = "toot-1".into();
    assert_eq!(requests, [&first, &second]);
}

#[tokio::test]
async fn a_scheduled_post_goes_out_when_it_is_due() {
    let setup = Setup::new().await;
    let at = unix_now() + 3;
    let post = setup.publish("Fresh bread", Some(at)).await;
    let other = setup.publish("Fresh cake", Some(at)).await;
    let last = setup.publish("Fresh rolls", later()).await;
    // It is Piggy that waits, and nothing leaves it before.
    let delivery = setup.wait(&post, "pending").await;
    assert_eq!(
        (&delivery["due_at"], &delivery["error"]),
        (&json!(at), &Value::Null)
    );
    // Another day, somebody may still change their mind in the last second.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let browser = setup.browser();
    assert_eq!(
        browser.unschedule(&other, &setup.channel).await,
        Value::Null
    );
    setup.wait(&other, "canceled").await;
    assert_eq!(setup.fake.take(), [""; 0]);

    let delivery = setup.wait(&post, "published").await;
    assert!(delivery["published_at"].as_i64().unwrap() >= at);
    assert_eq!(setup.fake.take(), [POST, &toot("toot-1")]);
    assert_eq!(setup.texts(), ["Fresh bread"]);
    setup.wait(&last, "pending").await;
    assert_eq!(
        browser.unschedule(&post, &setup.channel).await,
        "The post is going out on Mastodon already, so it cannot be stopped any more."
    );
}

/// Several accounts, and one of them has a bad day.
#[tokio::test]
async fn accounts_do_not_wait_for_each_other() {
    let setup = Setup::new().await;
    let (browser, fake) = (setup.browser(), &setup.fake);
    let cafe = browser.connect_mastodon(fake, OTHER_KEY).await;
    let post = browser.draft("Fresh bread", &[&setup.channel, &cafe]).await;
    let (go_on, ready) = oneshot::channel();
    fake.next(POST, Reaction::Wait(ready));
    let channels = [&*setup.channel, &*cafe];
    browser
        .push(publish(&post, "Fresh bread", None, &channels))
        .await;
    let is_out = async |channel: &str| {
        let state = browser.delivery(&post, channel).await.unwrap()["state"].take();
        state == "published"
    };
    while !is_out(channels[0]).await && !is_out(channels[1]).await {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    go_on.send(None).unwrap();
    for channel in channels {
        browser.wait(&post, channel, "published").await;
    }
    let accounts: Vec<&str> = {
        let service = fake.service();
        let toots = service.mastodon.toots.iter();
        toots.map(|toot| toot.account).collect()
    };
    assert!(accounts.contains(&"1") && accounts.contains(&"2"));
}

#[tokio::test]
async fn a_problem_that_passes_does_not_stop_a_post() {
    let setup = Setup::new().await;
    let server = &setup.server;
    // There is no network when it is due.
    server.move_account(NOWHERE).await;
    let post = setup.publish("Fresh bread", Some(unix_now() + 1)).await;
    let channel = &setup.channel;
    let has_failed = |delivery: &Value| delivery["error"].is_string();
    let delivery = setup.browser().wait_until(&post, channel, has_failed).await;
    assert_eq!(delivery["state"], "pending");
    assert_eq!(
        delivery["error"],
        "Mastodon cannot be reached at the moment. Piggy tries again."
    );
    server.move_account(setup.fake.url.as_str()).await;
    assert_eq!(setup.error(&post, "published").await, Value::Null);
    assert_eq!(setup.texts(), ["Fresh bread"]);

    // Nothing is published by an upload, so it does not matter whether it worked.
    let (browser, fake, image) = (setup.browser(), &setup.fake, id());
    upload_png(&browser, &image).await;
    let (post, request) = browser.draft_with(&image, "", &[channel]).await;
    fake.next("POST /api/v2/media", problem());
    fake.next("POST /api/v2/media", Reaction::Lost);
    browser.push(request).await;
    setup.wait(&post, "published").await;
    assert_eq!(fake.count("POST /api/v2/media"), 3);
    assert_eq!(setup.texts(), ["Fresh bread", "Look"]);
}

#[tokio::test]
async fn a_post_can_be_stopped_between_two_tries() {
    let setup = Setup::with(|options| options.retry_delay = 60).await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    setup.server.move_account(NOWHERE).await;
    let post = setup.publish("Fresh cake", None).await;
    let has_failed = |delivery: &Value| delivery["error"].is_string();
    let delivery = browser.wait_until(&post, channel, has_failed).await;
    assert_eq!(delivery["state"], "pending");
    assert_eq!(browser.unschedule(&post, channel).await, Value::Null);
    let delivery = setup.wait(&post, "canceled").await;
    assert_eq!(delivery["error"], Value::Null);
}

#[tokio::test]
async fn piggy_gives_up_if_the_next_try_would_be_too_late() {
    let setup = Setup::with(|options| options.retry_delay = 3600).await;
    setup.server.move_account(NOWHERE).await;
    let post = setup.publish("Fresh bread", None).await;
    assert_eq!(
        setup.error(&post, "failed").await,
        "Mastodon cannot be reached at the moment."
    );
}

/// A computer that starts may have no network yet.
#[tokio::test]
async fn a_look_that_fails_does_not_stop_a_post_either() {
    let setup = Setup::new().await;
    let post = setup.publish("Fresh bread", later()).await;
    let stopped = setup.crash().await;
    stopped.pass_time(-60).await;
    let url = stopped.fake.url.clone();
    stopped.server.move_account(NOWHERE).await;
    let setup = stopped.start();
    let has_failed = |delivery: &Value| delivery["error"].is_string();
    let browser = setup.browser();
    let delivery = browser.wait_until(&post, &setup.channel, has_failed).await;
    assert_eq!(delivery["state"], "pending");
    setup.server.move_account(url.as_str()).await;
    assert_eq!(setup.error(&post, "published").await, Value::Null);
    assert_eq!(setup.fake.take(), [APP, LIST, POST, &toot("toot-1")]);
}

#[tokio::test]
async fn a_post_that_was_due_while_piggy_was_stopped_goes_out_if_it_is_not_too_late() {
    for (late, state) in [(-14 * 60, "published"), (-16 * 60, "failed")] {
        let setup = Setup::new().await;
        let post = setup.publish("Fresh bread", later()).await;
        let stopped = setup.crash().await;
        stopped.pass_time(late).await;
        let setup = stopped.start();
        let error = setup.error(&post, state).await;
        // The database could be a backup, so Piggy looks first.
        assert_eq!(setup.fake.take()[..2], [APP, LIST]);
        if state == "failed" {
            assert_eq!(error, MISSED);
            assert_eq!(setup.texts(), [""; 0]);
        } else {
            assert_eq!(setup.texts(), ["Fresh bread"]);
        }
    }
}

/// An offline device can send it later than its time.
#[tokio::test]
async fn a_request_that_comes_a_bit_late_still_counts() {
    let setup = Setup::new().await;
    let post = setup.publish("Fresh bread", Some(unix_now() - 60)).await;
    setup.wait(&post, "published").await;
    let post = setup.publish("Old bread", Some(unix_now() - 3600)).await;
    assert_eq!(setup.error(&post, "failed").await, MISSED);
    assert_eq!(setup.texts(), ["Fresh bread"]);
}

#[tokio::test]
async fn a_slow_upload_does_not_stop_a_post() {
    let setup = Setup::new().await;
    let post = setup.upload_while_time_passes(-50 * 60).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.texts(), ["Look"]);

    // The computer slept in the meantime.
    let setup = Setup::new().await;
    let post = setup.upload_while_time_passes(-70 * 60).await;
    assert_eq!(setup.error(&post, "failed").await, MISSED);
    assert_eq!(setup.fake.take(), ["POST /api/v2/media"]);
}

#[tokio::test]
async fn a_post_waits_again_if_the_clock_goes_back() {
    let setup = Setup::new().await;
    let post = setup.upload_while_time_passes(3600).await;
    let waits = |delivery: &Value| delivery["check_at"] == delivery["due_at"];
    let browser = setup.browser();
    let delivery = browser.wait_until(&post, &setup.channel, waits).await;
    assert_eq!(delivery["state"], "pending");
    assert_eq!(setup.texts(), [""; 0]);
}

#[tokio::test]
async fn a_post_that_arrived_without_an_answer_is_found_by_its_text() {
    let setup = Setup::new().await;
    // Others that it could be mixed up with: an older one with the same text, and an answer.
    setup.fake.service().mastodon.toots.extend([
        Toot {
            created_at: unix_now() - 2 * 24 * 60 * 60,
            ..Toot::new("old", "Fresh bread")
        },
        Toot {
            reply_to: Some("somebody".into()),
            ..Toot::new("answer", "Fresh bread")
        },
    ]);
    setup.fake.next(POST, Reaction::Lost);
    let post = setup.publish("Fresh bread", None).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    assert_eq!(delivery["url"], "https://example.social/@bakery/toot-3");
    let texts = ["toot-3", "answer"].map(|id| format!("{}/source", toot(id)));
    let mut requests = setup.fake.take();
    requests.sort();
    let mut expected = [[POST, APP, LIST].map(String::from).to_vec(), texts.to_vec()].concat();
    expected.sort();
    assert_eq!(requests, expected);
}

#[tokio::test]
async fn a_post_that_did_not_arrive_is_only_sent_again_if_the_user_says_so() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    setup.fake.next(POST, problem());
    let post = setup.publish("Fresh bread", None).await;
    assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
    assert_eq!(setup.fake.take(), [POST, APP, LIST]);
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.take(), [APP, LIST, POST, &toot("toot-1")]);

    // It arrives late, after Piggy looked for it.
    setup.fake.next(POST, problem());
    let post = setup.publish("Fresh cake", None).await;
    setup.wait(&post, "failed").await;
    let late = Toot::new("late", "Fresh cake");
    setup.fake.service().mastodon.toots.push(late);
    setup.fake.take();
    browser.retry(&post, "Fresh cake", &setup.channel).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(
        delivery["error"],
        "The post had arrived at Mastodon the first time, so it was not sent again."
    );
    assert_eq!(delivery["remote_id"], "late");
    assert_eq!(setup.fake.count(POST), 0);
}

#[tokio::test]
async fn a_post_that_cannot_be_told_apart_is_left_to_the_user() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    // The user writes something in the app at the same time.
    let other = Toot::new("other", "Good morning");
    setup.fake.service().mastodon.toots.push(other);
    setup.fake.next(POST, problem());
    let post = setup.publish("Fresh bread", None).await;
    let delivery = browser.outcome(&post, &setup.channel).await;
    assert_eq!(delivery["state"], "unknown");
    assert_eq!(
        delivery["error"],
        "Mastodon has a post with this text or at this time, but Piggy cannot tell whether it is this one. Look on Mastodon, and then say here what you found."
    );
    // Without the account, a check could only say less than that.
    browser.remove_account(&setup.channel).await;
    browser.check().await;
    assert_eq!(setup.wait(&post, "unknown").await, delivery);
    browser.connect_mastodon(&setup.fake, KEY).await;
    browser.resolve(&post, &setup.channel, false).await;
    setup.wait(&post, "failed").await;
    // The user knows better than another look.
    setup.fake.take();
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.take(), [POST, &toot("toot-2")]);
}

#[tokio::test]
async fn a_post_with_the_same_text_can_be_another_one() {
    let same = Toot {
        files: 1,
        warning: "Food".into(),
        ..Toot::new("other", "Look")
    };
    let other = Toot {
        application: "Web",
        ..same.clone()
    };
    for (toot, state) in [
        (same.clone(), "published"),
        (
            Toot {
                files: 0,
                ..same.clone()
            },
            "unknown",
        ),
        (
            Toot {
                warning: String::new(),
                ..same.clone()
            },
            "unknown",
        ),
        // An old server does not say it.
        (
            Toot {
                application: "",
                ..same.clone()
            },
            "published",
        ),
        // The user could have connected the account with another application since.
        (other.clone(), "unknown"),
        // Certainly not from Piggy.
        (
            Toot {
                text: "Good morning".into(),
                ..other.clone()
            },
            "failed",
        ),
        (
            Toot {
                files: 0,
                ..other.clone()
            },
            "failed",
        ),
        (
            Toot {
                created_at: unix_now() - 3600,
                ..other
            },
            "failed",
        ),
    ] {
        let setup = Setup::new().await;
        let (browser, image) = (setup.browser(), id());
        upload_png(&browser, &image).await;
        let (post, mut request) = browser.draft_with(&image, "", &[&setup.channel]).await;
        let settings = json!({ "spoiler_text": "Food" });
        let choice = json!({
            "type": "save_settings", "post": post, "channel": setup.channel, "settings": settings,
        });
        browser.push(with_id(choice)).await;
        request["deliveries"][0]["settings"] = settings;
        setup.fake.service().mastodon.toots.push(toot.clone());
        setup.fake.next(POST, problem());
        browser.push(request).await;
        let delivery = browser.outcome(&post, &setup.channel).await;
        assert_eq!(delivery["state"], state, "{toot:?}");
    }
}

/// No two clocks are the same, and Piggy may have sent the post late.
#[tokio::test]
async fn only_a_post_from_about_the_same_time_can_be_the_one() {
    for (minutes, state) in [
        (-6, "failed"),
        (-4, "unknown"),
        (19, "unknown"),
        (21, "failed"),
    ] {
        let setup = Setup::new().await;
        let other = Toot {
            created_at: unix_now() + minutes * 60,
            ..Toot::new("other", "Good morning")
        };
        setup.fake.service().mastodon.toots.push(other);
        setup.fake.next(POST, problem());
        let post = setup.publish("Fresh bread", None).await;
        let delivery = setup.browser().outcome(&post, &setup.channel).await;
        assert_eq!(delivery["state"], state, "{minutes}");
    }
}

/// Mastodon does not list more than 40 at once, and Piggy does not ask for more than 400.
#[tokio::test]
async fn a_post_can_be_behind_many_others() {
    for (oldest, state) in [(0, "unknown"), (-3600, "failed")] {
        let setup = Setup::new().await;
        let answers = (0..400).map(|index| Toot {
            reply_to: Some("somebody".into()),
            created_at: unix_now() + if index == 0 { oldest } else { 3600 },
            ..Toot::new(&format!("answer-{index}"), "Thank you")
        });
        setup.fake.service().mastodon.toots.extend(answers);
        setup.fake.next(POST, problem());
        let post = setup.publish("Fresh bread", None).await;
        let delivery = setup.browser().outcome(&post, &setup.channel).await;
        let error = match state {
            "failed" => NOT_THERE,
            _ => {
                "Mastodon has so many posts that Piggy cannot tell whether this one is there. Look on Mastodon, and then say here what you found."
            }
        };
        assert_eq!(
            (&delivery["state"], &delivery["error"]),
            (&json!(state), &json!(error))
        );
    }
}

#[tokio::test]
async fn two_servers_can_give_their_posts_the_same_ids() {
    let setup = Setup::new().await;
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "published").await;
    let other = Fake::start().await;
    let browser = setup.browser();
    let channel = browser.connect_mastodon(&other, KEY).await;
    let post = browser.draft("Fresh cake", &[&channel]).await;
    other.next(POST, Reaction::Lost);
    browser.retry(&post, "Fresh cake", &channel).await;
    let delivery = browser.outcome(&post, &channel).await;
    assert_eq!(
        (&delivery["state"], &delivery["remote_id"]),
        (&json!("published"), &json!("toot-1"))
    );
}

#[tokio::test]
async fn a_post_of_a_thread_is_not_taken_for_another_one() {
    let setup = Setup::new().await;
    let thread = setup.publish_thread(&["One", "Two"]).await;
    setup.wait(&thread, "published").await;
    {
        // The user deletes the first one, so Mastodon forgets what the second one is an answer to.
        let toots = &mut setup.fake.service().mastodon.toots;
        toots.remove(0);
        toots[0].reply_to = None;
    }
    setup.fake.next(POST, problem());
    let post = setup.publish("Two", None).await;
    assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
}

/// It is online already, but Piggy does not have its id yet.
#[tokio::test]
async fn a_post_that_is_being_sent_is_not_taken_for_another_one() {
    let busy = "Another post is going out on Mastodon at the moment.";
    for is_retry in [false, true] {
        let setup = Setup::new().await;
        let browser = setup.browser();
        let post = browser.draft("Fresh bread", &[&setup.channel]).await;
        if is_retry {
            setup.fake.next(POST, problem());
            browser.retry(&post, "Fresh bread", &setup.channel).await;
            setup.wait(&post, "failed").await;
        }
        let (go_on, ready) = oneshot::channel();
        setup.fake.next(TOOT, Reaction::Wait(ready));
        let other = setup.publish("Fresh bread", None).await;
        setup.fake.until(TOOT).await;
        if !is_retry {
            setup.fake.next(POST, problem());
        }
        browser.retry(&post, "Fresh bread", &setup.channel).await;
        let has_to_wait =
            |delivery: &Value| delivery["error"].as_str().unwrap_or("").contains(busy);
        let channel = &setup.channel;
        let delivery = browser.wait_until(&post, channel, has_to_wait).await;
        let state = if is_retry { "pending" } else { "unknown" };
        assert_eq!(delivery["state"], state);

        go_on.send(None).unwrap();
        let other = setup.wait(&other, "published").await;
        assert_eq!(other["remote_id"], "toot-1");
        let sql = "UPDATE delivery SET check_at = unixepoch() WHERE state = 'unknown' RETURNING 1";
        if is_retry {
            let delivery = setup.wait(&post, "published").await;
            assert_eq!(delivery["remote_id"], "toot-2");
        } else {
            setup.server.sql(sql).await;
            setup.server.app.publisher.wake();
            assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
        }
    }
}

/// One of them arrived, and nobody knows which one.
#[tokio::test]
async fn two_lost_posts_with_the_same_text_are_left_to_the_user() {
    let setup = Setup::with(|options| options.lookup_delay = 3600).await;
    let mut posts = Vec::new();
    for reaction in [Reaction::Lost, problem()] {
        setup.fake.next(POST, reaction);
        let post = setup.publish("Fresh bread", None).await;
        setup.wait(&post, "unknown").await;
        posts.push(post);
    }
    let sql = "UPDATE delivery SET check_at = unixepoch() RETURNING 1";
    setup.server.sql(sql).await;
    let browser = setup.browser();
    browser.check().await;
    for post in &posts {
        let delivery = browser.outcome(post, &setup.channel).await;
        assert_eq!(delivery["state"], "unknown");
        let error = delivery["error"].as_str().unwrap();
        assert!(error.contains("cannot tell"), "{error}");
    }
}

/// So if the first attempt was only slow, Mastodon answers with that one.
#[tokio::test]
async fn a_retry_with_the_same_content_has_the_same_key() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let post = browser.draft("Fresh bread", &[&setup.channel]).await;
    let backup = setup.server.back_up().await;
    for _ in 0..2 {
        setup.fake.next(POST, problem());
        browser.retry(&post, "Fresh bread", &setup.channel).await;
        setup.wait(&post, "failed").await;
    }
    let (id, failed) = browser.rows("delivery").await.remove(0);
    drop(browser);

    // Browsers know the key too.
    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    browser.restore(&id, failed, 0).await;
    setup.fake.next(POST, problem());
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    setup.wait(&post, "failed").await;
    let (old, new) = (segment(&post, "Fresh bread"), segment(&post, "Fresh cake"));
    browser.push(save(&post, &[old], &[new])).await;
    browser.retry(&post, "Fresh cake", &setup.channel).await;
    setup.wait(&post, "published").await;
    let keys = setup.keys();
    assert_eq!(keys.len(), 4);
    assert!(keys[1..3].iter().all(|key| *key == keys[0]));
    assert_ne!(keys[3], keys[0]);
}

/// While Piggy looks for the first attempt, the delivery is about that one.
#[tokio::test]
async fn an_earlier_attempt_keeps_its_key() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    setup.fake.next(POST, problem());
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "failed").await;
    let (bread, cake) = (segment(&post, "Fresh bread"), segment(&post, "Fresh cake"));
    let edit = save(&post, from_ref(&bread), from_ref(&cake));
    browser.push(edit).await;
    let other = Toot::new("other", "Good morning");
    setup.fake.service().mastodon.toots.push(other);
    browser.retry(&post, "Fresh cake", &setup.channel).await;
    browser.outcome(&post, &setup.channel).await;
    browser.resolve(&post, &setup.channel, false).await;
    browser.push(save(&post, &[cake], &[bread])).await;
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    setup.wait(&post, "published").await;
    let keys = setup.keys();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0], keys[1]);
}

#[tokio::test]
async fn a_retry_of_a_post_that_was_deleted_says_so() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    // It arrives, and Mastodon does not list it yet.
    setup.fake.next(POST, Reaction::Lost);
    let nothing = Reaction::Answer(200, &[], json!([]));
    setup.fake.next(LIST, nothing);
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "failed").await;
    setup.fake.service().mastodon.toots.clear();
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    assert_eq!(
        setup.error(&post, "failed").await,
        "Mastodon published this before, and the post was deleted there since. Change it, or publish it again in an hour."
    );
}

/// While the user is there, and once more when the post is due.
#[tokio::test]
async fn piggy_looks_at_once_for_a_post_that_goes_out_later() {
    let down = "Mastodon has a problem at the moment (503 Service Unavailable). Piggy tries again.";
    for is_down in [false, true] {
        let setup = Setup::new().await;
        let (browser, image) = (setup.browser(), id());
        upload_png(&browser, &image).await;
        let (post, mut request) = browser.draft_with(&image, "", &[&setup.channel]).await;
        setup.fake.next(POST, problem());
        browser.push(request.clone()).await;
        setup.wait(&post, "failed").await;
        setup.fake.take();
        if is_down {
            setup.fake.next(LIST, problem());
        }
        let at = unix_now() + 3;
        request["at"] = at.into();
        browser.push(with_id(request)).await;
        let waits = |delivery: &Value| delivery["check_at"] == at;
        let delivery = browser.wait_until(&post, &setup.channel, waits).await;
        assert_eq!(setup.fake.take(), [APP, LIST]);
        assert!(unix_now() < at);
        assert_eq!(delivery["state"], "pending");
        let error = if is_down { json!(down) } else { Value::Null };
        assert_eq!(delivery["error"], error);

        let delivery = setup.wait(&post, "published").await;
        assert!(delivery["published_at"].as_i64().unwrap() >= at);
        let toot = toot("toot-1");
        let requests = [APP, LIST, "POST /api/v2/media", POST, &toot];
        assert_eq!(setup.fake.take(), requests);
    }
}

#[tokio::test]
async fn a_first_attempt_that_arrives_while_the_retry_waits_is_not_repeated() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    setup.fake.next(POST, problem());
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "failed").await;
    let (old, new) = (segment(&post, "Fresh bread"), segment(&post, "Fresh cake"));
    browser.push(save(&post, &[old], &[new])).await;
    let request = publish(&post, "Fresh cake", later(), &[&setup.channel]);
    browser.push(request).await;
    let waits = |delivery: &Value| delivery["check_at"] == delivery["due_at"];
    browser.wait_until(&post, &setup.channel, waits).await;
    let late = Toot::new("late", "Fresh bread");
    setup.fake.service().mastodon.toots.push(late);
    setup.make_due().await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["remote_id"], "late");
    assert_eq!(delivery["content"]["segments"][0]["text"], "Fresh bread");
    assert_eq!(
        delivery["error"],
        "The post had arrived at Mastodon the first time, so it was not sent again."
    );
    assert_eq!(setup.texts(), ["Fresh bread"]);
}

impl Setup {
    /// Schedules a retry with another text, for which Piggy has looked for the first attempt already.
    async fn let_a_retry_wait(&self) -> String {
        let browser = self.browser();
        self.fake.next(POST, problem());
        let post = self.publish("Fresh bread", None).await;
        self.wait(&post, "failed").await;
        let (old, new) = (segment(&post, "Fresh bread"), segment(&post, "Fresh cake"));
        browser.push(save(&post, &[old], &[new])).await;
        let request = publish(&post, "Fresh cake", later(), &[&self.channel]);
        browser.push(request).await;
        let waits = |delivery: &Value| delivery["check_at"] == delivery["due_at"];
        browser.wait_until(&post, &self.channel, waits).await;
        self.fake.take();
        post
    }
}

#[tokio::test]
async fn a_retry_that_waits_can_be_taken_back_without_another_look() {
    for is_down in [false, true] {
        let setup = Setup::new().await;
        let post = setup.let_a_retry_wait().await;
        let browser = setup.browser();
        let waiting = browser.delivery(&post, &setup.channel).await.unwrap();
        if is_down {
            setup.server.move_account(NOWHERE).await;
        }
        browser.unschedule(&post, &setup.channel).await;
        let canceled = browser.delivery(&post, &setup.channel).await.unwrap();
        assert_eq!(canceled["state"], "canceled");
        for field in ["content", "due_at", "doubt", "error"] {
            assert_eq!(canceled[field], waiting[field], "{field}");
        }
        assert_eq!(setup.fake.take(), [""; 0]);

        // Another attempt, which only a browser knows about, does not change that.
        let lost = publish(&post, "Fresh tea", None, &[&setup.channel]);
        browser.restore(&id(), sent(&lost, -60), 0).await;
        let delivery = browser.delivery(&post, &setup.channel).await.unwrap();
        assert_eq!(delivery["state"], "canceled");
        assert_eq!(
            delivery["doubt"]["content"]["segments"][0]["text"],
            "Fresh tea"
        );
    }
}

#[tokio::test]
async fn a_retry_that_waits_fails_if_its_account_is_gone() {
    let setup = Setup::new().await;
    let post = setup.let_a_retry_wait().await;
    setup.browser().remove_account(&setup.channel).await;
    setup.make_due().await;
    let delivery = setup.wait(&post, "failed").await;
    assert_eq!(delivery["error"], "This channel is not connected any more.");
    assert_eq!(delivery["content"]["segments"][0]["text"], "Fresh cake");
}

/// Piggy has looked for the first one already, but not for the one that only the browser knows about.
#[tokio::test]
async fn piggy_looks_for_an_attempt_that_a_browser_brings_back_while_a_retry_waits() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    setup.fake.next(POST, problem());
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "failed").await;
    let request = publish(&post, "Fresh bread", later(), &[&setup.channel]);
    browser.push(request).await;
    let waits = |delivery: &Value| delivery["check_at"] == delivery["due_at"];
    browser.wait_until(&post, &setup.channel, waits).await;
    let out = Toot::new("out", "Fresh cake");
    setup.fake.service().mastodon.toots.push(out);
    let lost = publish(&post, "Fresh cake", None, &[&setup.channel]);
    browser.restore(&id(), sent(&lost, 60), 0).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["remote_id"], "out");
    assert_eq!(setup.texts(), ["Fresh cake"]);
}

/// It is not there when Piggy looks for the first one, or it is so near to that one that the user has to look.
#[tokio::test]
async fn an_attempt_that_a_browser_brings_back_during_the_last_look_is_not_repeated() {
    for age in [3600, 0] {
        let setup = Setup::new().await;
        let browser = setup.browser();
        let post = setup.let_a_retry_wait().await;
        let (go_on, ready) = oneshot::channel();
        setup.fake.next(LIST, Reaction::Wait(ready));
        setup.make_due().await;
        setup.fake.until(LIST).await;
        let out = Toot {
            created_at: unix_now() - age,
            ..Toot::new("out", "Fresh tea")
        };
        setup.fake.service().mastodon.toots.push(out);
        let lost = publish(&post, "Fresh tea", None, &[&setup.channel]);
        browser.restore(&id(), sent(&lost, -age), 0).await;
        go_on.send(None).unwrap();
        let delivery = browser.outcome(&post, &setup.channel).await;
        if age == 0 {
            assert_eq!(delivery["state"], "unknown");
            browser.resolve(&post, &setup.channel, false).await;
            browser.retry(&post, "Fresh cake", &setup.channel).await;
        }
        let delivery = setup.wait(&post, "published").await;
        assert_eq!(delivery["remote_id"], "out");
        assert_eq!(setup.texts(), ["Fresh tea"]);
    }
}

/// Mastodon only lists 40 at once, and the first attempt could be behind them.
#[tokio::test]
async fn a_retry_for_later_goes_out_although_the_user_wrote_a_lot_since() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    setup.fake.next(POST, problem());
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "failed").await;
    let request = publish(&post, "Fresh bread", later(), &[&setup.channel]);
    browser.push(request).await;
    let waits = |delivery: &Value| delivery["check_at"] == delivery["due_at"];
    browser.wait_until(&post, &setup.channel, waits).await;
    let answers = (0..45).map(|index| Toot {
        created_at: unix_now() + 1800,
        ..Toot::new(&format!("answer-{index}"), "Thank you")
    });
    setup.fake.service().mastodon.toots.extend(answers);
    setup.make_due().await;
    let delivery = browser.outcome(&post, &setup.channel).await;
    assert_eq!(delivery["state"], "published");
    assert_eq!(delivery["error"], Value::Null);
}

#[tokio::test]
async fn a_look_that_fails_is_tried_again() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    setup.fake.next(POST, Reaction::Lost);
    setup.fake.next(LIST, problem());
    let post = setup.publish("Fresh bread", None).await;
    let could_not_look = |delivery: &Value| {
        let error = delivery["error"].as_str().unwrap_or_default();
        error.contains("could not look for it")
    };
    browser
        .wait_until(&post, &setup.channel, could_not_look)
        .await;
    assert_eq!(browser.check().await.status(), StatusCode::NO_CONTENT);
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.count(POST), 1);
}

#[tokio::test]
async fn a_crash_while_a_post_is_sent_does_not_publish_it_twice() {
    for has_arrived in [true, false] {
        let setup = Setup::new().await;
        let (go_on, ready) = oneshot::channel();
        if has_arrived {
            setup.fake.next(POST, Reaction::Silent);
        } else {
            setup.fake.next(POST, Reaction::Wait(ready));
        }
        let post = setup.publish("Fresh bread", None).await;
        setup.wait(&post, "submitting").await;
        setup.fake.until(POST).await;
        while has_arrived && setup.texts().is_empty() {
            tokio::task::yield_now().await;
        }
        let stopped = setup.crash().await;
        drop(go_on);
        stopped.fake.take();
        let setup = stopped.start();
        if has_arrived {
            let delivery = setup.wait(&post, "published").await;
            assert_eq!(delivery["error"], Value::Null);
        } else {
            assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
        }
        assert_eq!(setup.fake.count(POST), 0);
        assert_eq!(setup.texts().len(), usize::from(has_arrived));
    }
}

#[tokio::test]
async fn a_thread_that_stops_says_what_is_missing() {
    let setup = Setup::new().await;
    let texts = ["One", "Two", "Three"];
    // The second one is refused.
    setup.fake.next(POST, works());
    setup.fake.next(POST, refusal());
    let post = setup.publish_thread(&texts).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(
        delivery["error"],
        "The thread stopped after 1 of its 3 posts, and the rest is missing. Mastodon refused this: Validation failed: No"
    );
    assert_eq!(delivery["url"], "https://example.social/@bakery/toot-1");
    assert_eq!(setup.texts(), ["One"]);

    // It may have arrived, and Piggy only looks for it, also if no browser is there. The third one is missing in any
    // case.
    for (reaction, amount) in [(Reaction::Lost, 2), (problem(), 1)] {
        setup.fake.service().mastodon.toots.clear();
        setup.fake.next(POST, works());
        setup.fake.next(POST, reaction);
        let post = setup.publish_thread(&texts).await;
        let error =
            format!("The thread stopped after {amount} of its 3 posts, and the rest is missing.");
        let is_clear = |delivery: &Value| delivery["error"] == *error;
        let browser = setup.browser();
        let delivery = browser.wait_until(&post, &setup.channel, is_clear).await;
        assert_eq!(delivery["state"], "published");
        assert_eq!(delivery["check_at"], Value::Null);
        assert_eq!(setup.texts(), texts[..amount]);
    }
}

#[tokio::test]
async fn a_thread_can_be_complete_although_it_stopped() {
    let setup = Setup::new().await;
    setup.fake.next(POST, works());
    setup.fake.next(POST, problem());
    setup.fake.next(APP, Reaction::Silent);
    let post = setup.publish_thread(&["One", "Two"]).await;
    assert_eq!(
        setup.error(&post, "published").await,
        "The thread stopped after 1 of its 2 posts, and the rest may be missing. Mastodon has a problem at the moment (503 Service Unavailable). The next post may have arrived anyway, so Piggy is going to look for it."
    );
}

#[tokio::test]
async fn a_thread_stops_if_its_account_changes() {
    for (is_removed, reason) in [
        (true, "This channel is not connected any more."),
        (false, "Mastodon was connected again in the meantime."),
    ] {
        let setup = Setup::new().await;
        let (go_on, ready) = oneshot::channel();
        setup.fake.next(TOOT, Reaction::Wait(ready));
        let post = setup.publish_thread(&["One", "Two"]).await;
        setup.fake.until(TOOT).await;
        let browser = setup.browser();
        if is_removed {
            browser.remove_account(&setup.channel).await;
        } else {
            browser.connect_mastodon(&setup.fake, NEW_KEY).await;
        }
        go_on.send(None).unwrap();
        assert_eq!(
            setup.error(&post, "published").await,
            format!("The thread stopped after 1 of its 2 posts, and the rest is missing. {reason}")
        );
        assert_eq!(setup.texts(), ["One"]);
    }
}

#[tokio::test]
async fn a_late_answer_says_nothing_about_a_new_login() {
    for (is_removed, state) in [(true, "gone"), (false, "ready")] {
        let setup = Setup::new().await;
        let (go_on, ready) = oneshot::channel();
        setup.fake.next(POST, Reaction::Wait(ready));
        let post = setup.publish("Fresh bread", None).await;
        setup.fake.until(POST).await;
        let browser = setup.browser();
        if is_removed {
            browser.remove_account(&setup.channel).await;
        } else {
            browser.connect_mastodon(&setup.fake, NEW_KEY).await;
        }
        let revoked = Reaction::Answer(401, &[], json!({}));
        go_on.send(Some(revoked)).unwrap();
        setup.wait(&post, "failed").await;
        assert_eq!(browser.channel_data(&setup.channel).await["state"], state);
    }
}

#[tokio::test]
async fn a_crash_in_the_middle_of_a_thread_does_not_publish_anything_twice() {
    for (texts, error) in [
        (&["One", "Two"][..], Value::Null),
        (
            &["One", "Two", "Three"][..],
            "The thread stopped after 2 of its 3 posts, and the rest is missing.".into(),
        ),
    ] {
        let setup = Setup::new().await;
        setup.fake.next(POST, works());
        setup.fake.next(POST, Reaction::Silent);
        let post = setup.publish_thread(texts).await;
        while setup.texts().len() < 2 {
            tokio::task::yield_now().await;
        }
        let stopped = setup.crash().await;
        stopped.fake.take();
        let setup = stopped.start();
        let is_clear = |delivery: &Value| delivery["check_at"].is_null();
        let browser = setup.browser();
        let delivery = browser.wait_until(&post, &setup.channel, is_clear).await;
        assert_eq!(delivery["state"], "published");
        assert_eq!(delivery["error"], error);
        assert_eq!(delivery["parts"], json!(["toot-1", "toot-2"]));
        assert_eq!(setup.fake.count(POST), 0);
    }
}

#[tokio::test]
async fn a_rate_limit_only_delays_a_post() {
    let setup = Setup::new().await;
    let limited = |until: i64| {
        let until = String::leak(to_iso(until).replace(".000Z", ".123456Z"));
        let headers: &'static [_] = Vec::leak(vec![("x-ratelimit-reset", &*until)]);
        Reaction::Answer(429, headers, json!({ "error": "Too many requests" }))
    };
    let until = unix_now() + 2;
    setup.fake.next(POST, limited(until));
    let post = setup.publish("Fresh bread", None).await;
    let is_limited = |delivery: &Value| delivery["check_at"] == until;
    let browser = setup.browser();
    let delivery = browser.wait_until(&post, &setup.channel, is_limited).await;
    assert_eq!(delivery["state"], "pending");
    assert_eq!(
        delivery["error"],
        "Mastodon takes no more requests for now, because there were too many. Piggy tries again."
    );
    let delivery = setup.wait(&post, "published").await;
    assert!(delivery["published_at"].as_i64().unwrap() >= until);
    // The same key, although it was not needed this time.
    let keys = setup.keys();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0], keys[1]);

    // It lasts so long that nobody wants the post any more.
    let until = unix_now() + 3600;
    setup.fake.next(POST, limited(until));
    let post = setup.publish("Fresh cake", None).await;
    let delivery = setup.wait(&post, "failed").await;
    assert_eq!(
        delivery["error"],
        "Mastodon takes no more requests for now, because there were too many."
    );
    assert!((delivery["retry_at"].as_i64().unwrap() - until).abs() <= 1);
}

#[tokio::test]
async fn a_post_that_mastodon_drops_was_not_published() {
    let dropped = "Mastodon did not publish this, because your server takes something in it for spam. Change it before you publish it again.";
    let setup = Setup::new().await;
    let missing = || Reaction::Answer(404, &[], json!({}));
    let post = setup.publish(SPAM, None).await;
    assert_eq!(setup.error(&post, "failed").await, dropped);
    // One wrong answer is not enough. The server can need a moment until it knows the post.
    for reaction in [missing(), problem()] {
        setup.fake.next(TOOT, reaction);
        let post = setup.publish("Fresh bread", None).await;
        assert_eq!(setup.error(&post, "published").await, Value::Null);
    }
}

/// Whatever the reason is, it says nothing about the post.
#[tokio::test]
async fn piggy_looks_for_a_post_if_it_cannot_ask_whether_it_was_dropped() {
    // If only one answer says that it was dropped, that is not enough either.
    for answers in [[503, 401], [503, 429], [503, 503], [503, 404], [404, 503]] {
        for (text, state, error) in [
            ("Fresh bread", "published", Value::Null),
            (SPAM, "failed", NOT_THERE.into()),
        ] {
            let setup = Setup::new().await;
            for status in answers {
                let answer = Reaction::Answer(status, &[], json!({}));
                setup.fake.next(TOOT, answer);
            }
            let post = setup.publish(text, None).await;
            let delivery = setup.browser().outcome(&post, &setup.channel).await;
            assert_eq!(
                (&delivery["state"], &delivery["error"]),
                (&json!(state), &error)
            );
            assert_eq!(setup.fake.count(POST), 1);
        }
    }
}

#[tokio::test]
async fn a_thread_goes_on_if_piggy_cannot_ask_whether_a_post_was_dropped() {
    let stopped = "The thread stopped after 2 of its 3 posts, and the rest is missing. The post before it is not on Mastodon any more.";
    for (second, error, texts) in [
        ("Two", Value::Null, vec!["One", "Two", "Three"]),
        (SPAM, json!(stopped), vec!["One"]),
    ] {
        let setup = Setup::new().await;
        for reaction in [works(), problem(), problem()] {
            setup.fake.next(TOOT, reaction);
        }
        let post = setup.publish_thread(&["One", second, "Three"]).await;
        assert_eq!(setup.error(&post, "published").await, error);
        assert_eq!(setup.texts(), texts);
        // Piggy did not have to look for one of them.
        assert_eq!(setup.fake.count(LIST), 0);
    }
}

#[tokio::test]
async fn a_backup_from_before_the_due_time_publishes_a_post_once() {
    let setup = Setup::new().await;
    let post = setup.publish("Fresh bread", later()).await;
    let backup = setup.server.back_up().await;
    let seq = *setup.server.app.latest_seq.borrow();
    // It did not go out in the meantime, and Piggy does not have to look for it.
    let setup = setup.crash().await.restore(backup);
    assert_eq!(*setup.server.app.latest_seq.borrow(), seq);
    let doubts = "SELECT count(*) FROM delivery WHERE doubt IS NOT NULL";
    assert_eq!(setup.server.sql(doubts).await, 0);
    setup.make_due().await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.take(), [POST, &toot("toot-1")]);
}

#[tokio::test]
async fn a_backup_from_after_the_due_time_publishes_nothing_twice() {
    let setup = Setup::new().await;
    let at = unix_now() + 1;
    let thread = setup.publish_thread(&["One", "Two"]).await;
    setup.wait(&thread, "published").await;
    let post = setup.publish("Fresh bread", Some(at)).await;
    let backup = setup.server.back_up().await;
    setup.wait(&post, "published").await;
    let setup = setup.crash().await;
    setup.fake.take();
    let setup = setup.restore(backup);
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["remote_id"], "toot-3");
    assert_eq!(setup.fake.count(POST), 0);
    assert_eq!(setup.texts(), ["One", "Two", "Fresh bread"]);
}

/// The backup is from before the user asked for them.
#[tokio::test]
async fn a_browser_brings_back_what_a_backup_does_not_have() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let mut posts = Vec::new();
    for text in ["Fresh bread", "Fresh cake", "Fresh rolls"] {
        posts.push(browser.draft(text, &[&setup.channel]).await);
    }
    let backup = setup.server.back_up().await;
    for (index, (text, at)) in [
        ("Fresh bread", None),
        ("Fresh cake", later()),
        ("Fresh rolls", later()),
    ]
    .into_iter()
    .enumerate()
    {
        let request = publish(&posts[index], text, at, &[&setup.channel]);
        browser.push(request).await;
    }
    setup.wait(&posts[0], "published").await;
    browser.unschedule(&posts[2], &setup.channel).await;
    let known = browser.rows("delivery").await;
    drop(browser);
    let setup = setup.crash().await.restore(backup);
    setup.fake.take();
    let browser = setup.browser();
    for (id, delivery) in known {
        browser.restore(&id, delivery, 0).await;
    }
    setup.wait(&posts[0], "published").await;
    // Nobody can have it yet, so Piggy does not look for it.
    setup.wait(&posts[1], "pending").await;
    setup.wait(&posts[2], "canceled").await;
    setup.make_due().await;
    setup.wait(&posts[1], "published").await;
    assert_eq!(setup.fake.take(), [POST, &toot("toot-2")]);
    assert_eq!(setup.texts(), ["Fresh bread", "Fresh cake"]);
}

/// Nobody else had these posts, so no service can say that there is nothing to publish any more.
#[tokio::test]
async fn a_browser_knows_what_became_of_a_post_that_a_backup_still_has() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let canceled = setup.publish("Fresh bread", later()).await;
    let published = setup.publish("Fresh cake", later()).await;
    let refused = setup.publish("Fresh buns", later()).await;
    let changed = setup.publish("Fresh rolls", later()).await;
    let backup = setup.server.back_up().await;
    for post in [&canceled, &published, &refused, &changed] {
        browser.unschedule(post, &setup.channel).await;
        setup.wait(post, "canceled").await;
    }
    // Two of them go out now instead, and one at another time.
    browser
        .retry(&published, "Fresh cake", &setup.channel)
        .await;
    setup.wait(&published, "published").await;
    setup.fake.next(POST, refusal());
    browser.retry(&refused, "Fresh buns", &setup.channel).await;
    setup.wait(&refused, "failed").await;
    let at = Some(unix_now() + 7200);
    let request = publish(&changed, "Fresh rolls", at, &[&setup.channel]);
    browser.push(request).await;
    let known = browser.rows("delivery").await;
    drop(browser);
    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    setup.wait(&canceled, "pending").await;
    for (id, delivery) in known {
        browser.restore(&id, delivery, 0).await;
    }
    setup.wait(&canceled, "canceled").await;
    setup.wait(&published, "published").await;
    setup.wait(&refused, "failed").await;
    assert_eq!(setup.wait(&changed, "pending").await["due_at"], json!(at));
}

/// Whichever of them comes first.
#[tokio::test]
async fn an_older_browser_does_not_bring_back_what_was_stopped() {
    for older_first in [true, false] {
        let setup = Setup::new().await;
        let browser = setup.browser();
        let canceled = browser.draft("Fresh bread", &[&setup.channel]).await;
        let refused = browser.draft("Fresh cake", &[&setup.channel]).await;
        let backup = setup.server.back_up().await;
        for (post, text) in [(&canceled, "Fresh bread"), (&refused, "Fresh cake")] {
            let request = publish(post, text, later(), &[&setup.channel]);
            browser.push(request).await;
        }
        let older = browser.rows("delivery").await;
        for post in [&canceled, &refused] {
            browser.unschedule(post, &setup.channel).await;
        }
        setup.fake.next(POST, refusal());
        browser.retry(&refused, "Fresh cake", &setup.channel).await;
        setup.wait(&refused, "failed").await;
        let newer = browser.rows("delivery").await;
        drop(browser);

        let setup = setup.crash().await.restore(backup);
        let browser = setup.browser();
        let mut known = [older, newer.clone()];
        if !older_first {
            known.reverse();
        }
        for (id, delivery) in known.into_iter().flatten() {
            browser.restore(&id, delivery, 0).await;
        }
        // The older browser comes once more, when the post would have been due.
        for (id, mut delivery) in newer.clone() {
            delivery["state"] = "pending".into();
            delivery["due_at"] = (unix_now() - 60).into();
            browser.restore(&id, delivery, 0).await;
        }
        for (_, delivery) in newer {
            let post = delivery["post"].as_str().unwrap();
            let now = browser.delivery(post, &setup.channel).await.unwrap();
            for field in ["request", "state", "error", "check_at"] {
                assert_eq!(now[field], delivery[field]);
            }
        }
    }
}

/// Also if both are from the same second.
#[tokio::test]
async fn the_later_request_counts() {
    for seconds in [0, 1] {
        let setup = Setup::new().await;
        let browser = setup.browser();
        let post = setup.publish("Fresh bread", later()).await;
        browser.unschedule(&post, &setup.channel).await;
        let (id, older) = browser.rows("delivery").await.remove(0);
        let backup = setup.server.back_up().await;
        let request = publish(&post, "Fresh bread", later(), &[&setup.channel]);
        browser.push(request).await;
        let sql = format!(
            "UPDATE delivery SET requested_at = {} + {seconds} RETURNING 1",
            older["requested_at"]
        );
        setup.server.sql(&sql).await;
        let (_, newer) = browser.rows("delivery").await.remove(0);
        browser.restore(&id, older, 0).await;
        let known = browser.delivery(&post, &setup.channel).await.unwrap();
        assert_eq!(known, newer);
        drop(browser);

        let setup = setup.crash().await.restore(backup);
        let browser = setup.browser();
        browser.restore(&id, newer.clone(), 0).await;
        let known = setup.wait(&post, "pending").await;
        assert_eq!(known["request"], newer["request"]);
    }
}

/// The user stopped it, and published something else instead.
#[tokio::test]
async fn a_newer_request_replaces_a_post_that_a_backup_still_has() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let post = setup.publish("Fresh bread", later()).await;
    let backup = setup.server.back_up().await;
    browser.unschedule(&post, &setup.channel).await;
    let (old, new) = (segment(&post, "Fresh bread"), segment(&post, "Fresh cake"));
    browser.push(save(&post, &[old], &[new])).await;
    setup.fake.next(POST, problem());
    setup.fake.next(APP, Reaction::Silent);
    browser.retry(&post, "Fresh cake", &setup.channel).await;
    setup.fake.until(APP).await;
    let (id, unknown) = browser.rows("delivery").await.remove(0);
    assert_eq!(unknown["state"], "unknown");
    drop(browser);
    let setup = setup.crash().await.restore(backup);
    setup.browser().restore(&id, unknown.clone(), 0).await;
    let delivery = setup.wait(&post, "failed").await;
    assert_eq!(delivery["request"], unknown["request"]);
    assert_eq!(delivery["error"], NOT_THERE);
}

/// The user had chosen another time, which only the browser still knows. So the restored server sends the post at the
/// old one, and gets no answer.
#[tokio::test]
async fn an_attempt_of_a_restored_server_is_not_forgotten() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let post = setup.publish("Fresh bread", later()).await;
    let backup = setup.server.back_up().await;
    browser.unschedule(&post, &setup.channel).await;
    let request = publish(&post, "Fresh bread", later(), &[&setup.channel]);
    browser.push(request).await;
    let (id, newer) = browser.rows("delivery").await.remove(0);
    assert_eq!(newer["state"], "pending");
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    setup.fake.next(POST, Reaction::Lost);
    setup.fake.next(APP, Reaction::Silent);
    setup.make_due().await;
    setup.wait(&post, "unknown").await;
    setup.fake.until(APP).await;
    setup.browser().restore(&id, newer, 0).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["remote_id"], "toot-1");
    assert_eq!(setup.texts(), ["Fresh bread"]);
}

/// The restored server has sent the first one, and one browser the third one. Nobody knows whether they are out.
/// Another browser brings back the second one, which has a place for only one of them.
#[tokio::test]
async fn a_post_does_not_replace_an_attempt_if_there_is_another_one() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let post = setup.publish("One", later()).await;
    let backup = setup.server.back_up().await;
    browser.unschedule(&post, &setup.channel).await;
    let (one, two) = (segment(&post, "One"), segment(&post, "Two"));
    browser
        .push(save(&post, from_ref(&one), from_ref(&two)))
        .await;
    let request = publish(&post, "Two", later(), &[&setup.channel]);
    browser.push(request).await;
    let (id, second) = browser.rows("delivery").await.remove(0);
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    browser.push(save(&post, &[one], &[two])).await;
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(POST, problem());
    setup.fake.next(APP, Reaction::Wait(ready));
    setup.make_due().await;
    setup.fake.until(APP).await;
    let third = publish(&post, "Three", None, &[&setup.channel]);
    browser.restore(&self::id(), sent(&third, 60), 0).await;
    browser.restore(&id, second, 0).await;
    go_on.send(None).unwrap();
    let delivery = setup.wait(&post, "failed").await;
    assert_eq!(delivery["error"], NOT_THERE);

    let third = Toot::new("three", "Three");
    setup.fake.service().mastodon.toots.push(third);
    browser.retry(&post, "Two", &setup.channel).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["remote_id"], "three");
    assert_eq!(setup.texts(), ["Three"]);
}

/// The later one failed, and may be out itself. So it has no place for what the restored server has sent.
#[tokio::test]
async fn a_later_post_that_failed_does_not_replace_an_attempt() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let post = setup.publish("Fresh bread", later()).await;
    let backup = setup.server.back_up().await;
    browser.unschedule(&post, &setup.channel).await;
    let (old, new) = (segment(&post, "Fresh bread"), segment(&post, "Fresh cake"));
    browser.push(save(&post, &[old], &[new])).await;
    setup.fake.next(POST, problem());
    browser.retry(&post, "Fresh cake", &setup.channel).await;
    setup.wait(&post, "failed").await;
    let (id, newer) = browser.rows("delivery").await.remove(0);
    assert_ne!(newer["doubt"], Value::Null);
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    let go_on = setup.send_without_an_answer().await;
    setup.browser().restore(&id, newer.clone(), 0).await;
    go_on.send(None).unwrap();
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["remote_id"], "toot-1");
    // What the later one has in doubt is not forgotten either.
    assert_eq!(delivery["doubt"], newer["doubt"]);
}

/// The other browser did not see that the user took it back.
#[tokio::test]
async fn an_older_browser_does_not_bring_back_what_was_canceled_next_to_an_attempt() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let post = setup.publish("Fresh bread", later()).await;
    let backup = setup.server.back_up().await;
    browser.unschedule(&post, &setup.channel).await;
    let (old, new) = (segment(&post, "Fresh bread"), segment(&post, "Fresh cake"));
    let edit = save(&post, &[old], &[new]);
    browser.push(edit.clone()).await;
    let request = publish(&post, "Fresh cake", later(), &[&setup.channel]);
    browser.push(request).await;
    let (id, older) = browser.rows("delivery").await.remove(0);
    browser.unschedule(&post, &setup.channel).await;
    let (_, newer) = browser.rows("delivery").await.remove(0);
    assert_eq!([&older["state"], &newer["state"]], ["pending", "canceled"]);
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    let go_on = setup.send_without_an_answer().await;
    browser.restore(&id, newer, 0).await;
    browser.restore(&id, older, 0).await;
    go_on.send(None).unwrap();
    // This one waits for the look that is running.
    browser.check().await;
    setup.wait(&post, "canceled").await;

    // What the restored server has sent is not forgotten.
    browser.push(edit).await;
    browser.retry(&post, "Fresh cake", &setup.channel).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["remote_id"], "toot-1");
    assert_eq!(setup.texts(), ["Fresh bread"]);
}

/// It may never have arrived.
#[tokio::test]
async fn a_request_without_an_answer_does_not_replace_a_post_that_waits() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let post = setup.publish("Fresh bread", later()).await;
    let known = setup.wait(&post, "pending").await;
    let lost = publish(&post, "Fresh bread", None, &[&setup.channel]);
    browser.restore(&id(), sent(&lost, 60), 0).await;
    setup.fake.until(LIST).await;
    let waits = |delivery: &Value| delivery["check_at"] == delivery["due_at"];
    let mut delivery = browser.wait_until(&post, &setup.channel, waits).await;
    // Piggy looks once more when the post is due.
    assert_eq!(delivery["doubt"].take()["was_looked_for"], true);
    assert_eq!(delivery, known);
}

/// A browser cannot know what the server is doing at the moment.
#[tokio::test]
async fn a_post_that_goes_out_is_not_replaced() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(POST, Reaction::Wait(ready));
    let post = setup.publish("Fresh bread", None).await;
    setup.fake.until(POST).await;
    let (id, mut newer) = browser.rows("delivery").await.remove(0);
    newer["request"] = self::id().into();
    newer["state"] = "canceled".into();
    newer["doubt"] = json!({
        "content": newer["content"], "reminder": false, "due_at": null, "submitted_at": 1,
    });
    browser.restore(&id, newer.clone(), 0).await;
    let delivery = setup.wait(&post, "submitting").await;
    assert_eq!(delivery["doubt"]["submitted_at"], 1);
    go_on.send(None).unwrap();
    setup.wait(&post, "published").await;
    browser.restore(&id, newer, 0).await;
    setup.wait(&post, "published").await;
}

#[tokio::test]
async fn a_request_to_mastodon_that_the_server_remembers_is_not_restored() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(POST, Reaction::Wait(ready));
    let post = setup.publish("Fresh bread", None).await;
    setup.fake.until(POST).await;
    let (id, older) = browser.rows("delivery").await.remove(0);
    assert_eq!(older["state"], "submitting");
    go_on.send(Some(refusal())).unwrap();
    setup.wait(&post, "failed").await;
    let request = publish(&post, "Fresh bread", later(), &[&setup.channel]);
    browser.push(request).await;
    browser.unschedule(&post, &setup.channel).await;
    let known = setup.wait(&post, "canceled").await;
    browser.restore(&id, older, 0).await;
    let delivery = browser.delivery(&post, &setup.channel).await.unwrap();
    assert_eq!(delivery, known);
}

/// The other browser knows about a newer request, but that one never went out.
#[tokio::test]
async fn a_browser_knows_that_a_post_is_online_although_it_was_canceled_later() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let post = browser.draft("Fresh bread", &[&setup.channel]).await;
    let backup = setup.server.back_up().await;
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    setup.wait(&post, "published").await;
    let (id, published) = browser.rows("delivery").await.remove(0);
    drop(browser);
    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    let request = publish(&post, "Fresh bread", later(), &[&setup.channel]);
    browser.push(request).await;
    browser.unschedule(&post, &setup.channel).await;
    browser.restore(&id, published, 0).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["url"], "https://example.social/@bakery/toot-1");
}

#[tokio::test]
async fn the_beginning_of_a_thread_stays_published_after_a_backup_is_restored() {
    let setup = Setup::new().await;
    let backup = setup.server.back_up().await;
    let (_go_on, ready) = oneshot::channel();
    setup.fake.next(POST, works());
    setup.fake.next(POST, Reaction::Wait(ready));
    let post = setup.publish_thread(&["One", "Two"]).await;
    let browser = setup.browser();
    let has_begun = |delivery: &Value| delivery["parts"] == json!(["toot-1"]);
    browser.wait_until(&post, &setup.channel, has_begun).await;
    let (id, begun) = browser.rows("delivery").await.remove(0);
    assert_eq!(begun["state"], "submitting");
    drop(browser);
    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    setup.fake.next(APP, problem());
    browser.restore(&id, begun, 0).await;
    assert_eq!(
        setup.error(&post, "published").await,
        "The thread stopped after 1 of its 2 posts, and the rest may be missing. A backup was restored, so Piggy looks whether the next post arrived."
    );
    // The user cannot say that nothing was published.
    let answer = browser.resolve(&post, &setup.channel, false).await;
    assert_eq!(answer, "Piggy knows by now what became of this post.");
}

/// The first attempt arrives late, and either the backup or the browser still knows that it could.
#[tokio::test]
async fn piggy_looks_for_an_earlier_attempt_after_a_backup_is_restored() {
    for is_in_backup in [true, false] {
        let setup = Setup::new().await;
        let browser = setup.browser();
        let post = browser.draft("Fresh bread", &[&setup.channel]).await;
        let mut backup = setup.server.back_up().await;
        setup.fake.next(POST, problem());
        browser.retry(&post, "Fresh bread", &setup.channel).await;
        setup.wait(&post, "failed").await;
        if is_in_backup {
            std::fs::remove_file(&backup).unwrap();
            backup = setup.server.back_up().await;
        }
        drop(browser);
        // Nothing runs that could look for it now.
        let stopped = setup.crash().await;
        let browser = stopped.server.browser(&stopped.cookie);
        let request = publish(&post, "Fresh bread", later(), &[&stopped.channel]);
        browser.push(request).await;
        let (id, mut pending) = browser.rows("delivery").await.remove(0);
        if is_in_backup {
            pending["doubt"] = Value::Null;
        }
        drop(browser);
        let late = Toot::new("late", "Fresh bread");
        stopped.fake.service().mastodon.toots.push(late);
        let setup = stopped.restore(backup);
        setup.browser().restore(&id, pending, 0).await;
        let delivery = setup.wait(&post, "published").await;
        assert_eq!(delivery["remote_id"], "late");
    }
}

#[tokio::test]
async fn a_post_fails_if_a_backup_does_not_have_its_account() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    let backup = server.back_up().await;
    let channel = browser.connect_mastodon(&fake, KEY).await;
    let post = browser.draft("Fresh bread", &[&channel]).await;
    browser
        .push(publish(&post, "Fresh bread", later(), &[&channel]))
        .await;
    let (id, pending) = browser.rows("delivery").await.remove(0);
    let cookie = browser.cookie;
    let server = server.restore(backup, &fake);
    let browser = server.browser(&cookie);
    browser.restore(&id, pending, 0).await;
    let delivery = browser.delivery(&post, &channel).await.unwrap();
    assert_eq!(delivery["state"], "failed");
    assert_eq!(
        delivery["error"],
        "A backup was restored that does not have this account. Add the account again in the settings, and then publish the post again."
    );
}

/// An older browser still thinks that it waits. The user has added the account again in the meantime.
#[tokio::test]
async fn a_canceled_post_stays_so_if_a_backup_does_not_have_its_account() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    let backup = server.back_up().await;
    let channel = browser.connect_mastodon(&fake, KEY).await;
    let post = browser.draft("Fresh bread", &[&channel]).await;
    let mut known = Vec::new();
    for _ in 0..2 {
        let request = publish(&post, "Fresh bread", later(), &[&channel]);
        browser.push(request).await;
        known.push(browser.rows("delivery").await.remove(0).1);
        browser.unschedule(&post, &channel).await;
    }
    let (id, canceled) = browser.rows("delivery").await.remove(0);
    let cookie = browser.cookie;
    let server = server.restore(backup, &fake);
    let browser = server.browser(&cookie);
    browser.restore(&id, canceled.clone(), 0).await;
    for is_connected in [false, true] {
        if is_connected {
            browser.connect_mastodon(&fake, KEY).await;
        }
        for pending in &known {
            browser.restore(&id, pending.clone(), 0).await;
            let delivery = browser.delivery(&post, &channel).await.unwrap();
            assert_eq!(delivery["state"], "canceled");
            assert_eq!(delivery["request"], canceled["request"]);
        }
    }
}

/// Buffer and Postiz still have the files that they got.
#[tokio::test]
async fn a_refusal_of_a_network_says_nothing_about_the_files_of_a_service() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let mastodon = browser.connect_mastodon(&fake, KEY).await;
    server.publisher();
    let (x, image) = (browser.channel("twitter").await, id());
    upload_png(&browser, &image).await;
    let (post, request) = browser.draft_with(&image, "", &[&x]).await;
    browser.push(request).await;
    browser.wait(&post, &x, "scheduled").await;
    let (post, request) = browser.draft_with(&image, "", &[&mastodon]).await;
    fake.next(POST, refusal());
    browser.push(request).await;
    browser.wait(&post, &mastodon, "failed").await;
    let files = "SELECT count(*) FROM remote_media";
    assert_eq!(server.sql(files).await, 1);
}

#[tokio::test]
async fn a_scheduled_post_fails_if_its_account_is_gone() {
    let setup = Setup::new().await;
    let post = setup.publish("Fresh bread", Some(unix_now() + 1)).await;
    setup.browser().remove_account(&setup.channel).await;
    assert_eq!(
        setup.error(&post, "failed").await,
        "This channel is not connected any more."
    );
    assert_eq!(setup.fake.take(), [""; 0]);
}

#[tokio::test]
async fn an_older_attempt_does_not_hide_that_the_post_was_canceled() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let post = browser.draft("Bread", &[&setup.channel]).await;
    let backup = setup.server.back_up().await;
    let due = unix_now() + 2;
    let first = publish(&post, "Bread", Some(due), &[&setup.channel]);
    browser.push(first).await;
    let (id, first) = browser.rows("delivery").await.remove(0);
    browser.unschedule(&post, &setup.channel).await;
    let second = publish(&post, "Bread", later(), &[&setup.channel]);
    browser.push(second).await;
    let (_, second) = browser.rows("delivery").await.remove(0);
    browser.unschedule(&post, &setup.channel).await;
    let (_, canceled) = browser.rows("delivery").await.remove(0);
    assert_eq!(canceled["state"], "canceled");
    drop(browser);

    // Three browsers stopped at different times, and the one that knows most comes first.
    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    browser.restore(&id, canceled, 0).await;
    while unix_now() < due {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    browser.restore(&id, first, 0).await;
    browser.restore(&id, second, 0).await;
    let delivery = browser.delivery(&post, &setup.channel).await.unwrap();
    assert_eq!(delivery["state"], "canceled");
    assert!(setup.texts().is_empty());
}

#[tokio::test]
async fn the_browser_that_saw_most_of_a_thread_counts() {
    let setup = Setup::new().await;
    let backup = setup.server.back_up().await;
    let (go_on, first) = oneshot::channel();
    let (_never, second) = oneshot::channel();
    setup.fake.next(POST, Reaction::Wait(first));
    setup.fake.next(POST, Reaction::Wait(second));
    let post = setup.publish_thread(&["One", "Two"]).await;
    setup.fake.until(POST).await;
    let browser = setup.browser();
    let (id, before) = browser.rows("delivery").await.remove(0);
    assert_eq!(before["parts"], json!([]));
    go_on.send(None).unwrap();
    let is_out = |delivery: &Value| delivery["parts"] == json!(["toot-1"]);
    let after = browser.wait_until(&post, &setup.channel, is_out).await;
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    setup.fake.next(APP, problem());
    let browser = setup.browser();
    browser.restore(&id, before, 0).await;
    let has_looked = |delivery: &Value| delivery["check_at"].as_i64() > Some(unix_now());
    browser.wait_until(&post, &setup.channel, has_looked).await;
    browser.restore(&id, after, 0).await;
    let delivery = browser.delivery(&post, &setup.channel).await.unwrap();
    assert_eq!(delivery["state"], "published");
    assert_eq!(delivery["parts"], json!(["toot-1"]));
}

#[tokio::test]
async fn piggy_looks_again_for_the_rest_of_a_thread_if_another_post_was_going_out() {
    let setup = Setup::with(|options| options.lookup_delay = 7200).await;
    setup.fake.next(POST, works());
    setup.fake.next(POST, Reaction::Lost);
    let thread = setup.publish_thread(&["One", "Two"]).await;
    setup.wait(&thread, "published").await;

    // The computer slept through all the looks, and another post goes out first.
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(POST, Reaction::Wait(ready));
    setup.fake.take();
    let other = setup.publish("Another one", None).await;
    setup.fake.until(POST).await;
    let sql = "UPDATE delivery SET submitted_at = submitted_at - 7200,
        requested_at = requested_at - 7200, published_at = published_at - 7200,
        check_at = unixepoch() WHERE state = 'published' RETURNING 1";
    setup.server.sql(sql).await;
    let browser = setup.browser();
    browser.check().await;
    let delivery = browser.delivery(&thread, &setup.channel).await.unwrap();
    assert!(delivery["check_at"].as_i64() > Some(unix_now()));

    go_on.send(None).unwrap();
    setup.wait(&other, "published").await;
}

/// The user edited it and scheduled it again, because the backup does not know that it is online.
#[tokio::test]
async fn a_browser_that_comes_late_stops_a_post_that_is_online_already() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let post = browser.draft("Fresh bread", &[&setup.channel]).await;
    let backup = setup.server.back_up().await;
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    setup.wait(&post, "published").await;
    let (id, mut published) = browser.rows("delivery").await.remove(0);
    published["requested_at"] = (unix_now() - 7200).into();
    setup.fake.service().mastodon.toots[0].created_at -= 7200;
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    let (old, new) = (segment(&post, "Fresh bread"), segment(&post, "Fresh cake"));
    browser.push(save(&post, &[old], &[new])).await;
    setup.fake.next(POST, problem());
    browser.retry(&post, "Fresh cake", &setup.channel).await;
    setup.wait(&post, "failed").await;
    let request = publish(&post, "Fresh cake", later(), &[&setup.channel]);
    browser.push(request).await;
    let waits = |delivery: &Value| delivery["check_at"] == delivery["due_at"];
    browser.wait_until(&post, &setup.channel, waits).await;
    browser.restore(&id, published, 0).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.texts(), ["Fresh bread"]);
}

/// Otherwise the pause depends on how long ago the attempt was.
#[tokio::test]
async fn piggy_looks_again_soon_if_another_post_was_going_out() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let (_never, ready) = oneshot::channel();
    setup.fake.next(POST, Reaction::Wait(ready));
    setup.publish("Good morning", None).await;
    setup.fake.until(POST).await;
    let post = browser.draft("Fresh bread", &[&setup.channel]).await;
    let lost = publish(&post, "Fresh bread", None, &[&setup.channel]);
    browser.restore(&id(), sent(&lost, -8 * 3600), 0).await;
    let has_looked = |delivery: &Value| delivery["check_at"].as_i64() > Some(unix_now());
    let delivery = browser.wait_until(&post, &setup.channel, has_looked).await;
    assert!(delivery["check_at"].as_i64() <= Some(unix_now() + 60));
}

/// Both attempts may be out, so Piggy has to look for both.
#[tokio::test]
async fn an_older_attempt_is_not_forgotten_because_of_a_newer_one() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let post = browser.draft("Fresh bread", &[&setup.channel]).await;
    let backup = setup.server.back_up().await;
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(POST, Reaction::Wait(ready));
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    setup.fake.until(POST).await;
    let (id, mut lost) = browser.rows("delivery").await.remove(0);
    assert_eq!(lost["state"], "submitting");
    go_on.send(None).unwrap();
    setup.wait(&post, "published").await;
    lost["requested_at"] = (unix_now() - 7200).into();
    setup.fake.service().mastodon.toots[0].created_at -= 7200;
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    let (old, new) = (segment(&post, "Fresh bread"), segment(&post, "Fresh cake"));
    browser.push(save(&post, &[old], &[new])).await;
    setup.fake.next(POST, problem());
    browser.retry(&post, "Fresh cake", &setup.channel).await;
    let failed = setup.wait(&post, "failed").await;
    assert!(!failed["doubt"].is_null());
    browser.restore(&id, lost, 0).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.texts(), ["Fresh bread"]);
}

#[tokio::test]
async fn a_thread_that_has_begun_is_published_although_it_was_canceled_later() {
    let setup = Setup::new().await;
    let backup = setup.server.back_up().await;
    let (_never, ready) = oneshot::channel();
    setup.fake.next(POST, works());
    setup.fake.next(POST, Reaction::Wait(ready));
    let post = setup.publish_thread(&["One", "Two"]).await;
    let browser = setup.browser();
    let has_begun = |delivery: &Value| delivery["parts"] == json!(["toot-1"]);
    browser.wait_until(&post, &setup.channel, has_begun).await;
    let (id, begun) = browser.rows("delivery").await.remove(0);
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    let mut canceled = begun.clone();
    canceled["request"] = self::id().into();
    canceled["key"] = canceled["request"].clone();
    canceled["requested_at"] = (begun["requested_at"].as_i64().unwrap() + 60).into();
    canceled["state"] = "canceled".into();
    canceled["parts"] = json!([]);
    for field in ["remote_id", "url", "published_at"] {
        canceled[field] = Value::Null;
    }
    browser.restore(&id, canceled, 0).await;
    browser.restore(&id, begun, 0).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["parts"], json!(["toot-1"]));
}

/// The look fails, which says nothing about a thread that is complete by now.
#[tokio::test]
async fn a_browser_can_complete_a_thread_during_a_look() {
    let setup = Setup::new().await;
    let backup = setup.server.back_up().await;
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(POST, works());
    setup.fake.next(POST, Reaction::Wait(ready));
    let post = setup.publish_thread(&["One", "Two"]).await;
    let browser = setup.browser();
    let has_begun = |delivery: &Value| delivery["parts"] == json!(["toot-1"]);
    browser.wait_until(&post, &setup.channel, has_begun).await;
    let (id, begun) = browser.rows("delivery").await.remove(0);
    go_on.send(None).unwrap();
    let complete = setup.wait(&post, "published").await;
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    setup.fake.take();
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(APP, Reaction::Wait(ready));
    browser.restore(&id, begun, 0).await;
    setup.fake.until(APP).await;
    browser.restore(&id, complete.clone(), 0).await;
    go_on.send(Some(problem())).unwrap();
    // This one waits for the look that is running.
    browser.check().await;
    let delivery = browser.delivery(&post, &setup.channel).await.unwrap();
    for field in ["state", "parts", "error", "check_at"] {
        assert_eq!(delivery[field], complete[field], "{field}");
    }
}

#[tokio::test]
async fn a_post_for_later_in_a_backup_is_not_published_twice() {
    let setup = Setup::new().await;
    let setup = setup.publish_what_a_backup_has_for_later().await;
    assert_eq!(setup.texts(), ["Fresh bread"]);
}

/// The user took back a later attempt with the same key, which says nothing about the first one.
#[tokio::test]
async fn a_first_attempt_that_arrives_late_is_not_repeated() {
    let setup = Setup::new().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    setup.fake.next(POST, problem());
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "failed").await;
    let request = publish(&post, "Fresh bread", later(), &[channel]);
    browser.push(request).await;
    let waits = |delivery: &Value| delivery["check_at"] == delivery["due_at"];
    browser.wait_until(&post, channel, waits).await;
    browser.unschedule(&post, channel).await;
    setup.wait(&post, "canceled").await;
    {
        let mut service = setup.fake.service();
        let mut requests = service.requests.iter();
        let first = requests.find(|request| request.name == POST).unwrap();
        let (headers, body) = (first.headers.clone(), first.body.clone());
        let mastodon = &mut service.mastodon;
        mastodon.answer(
            Some(KEY),
            &Method::POST,
            "/api/v1/statuses",
            &HashMap::new(),
            &headers,
            &body,
        );
    }
    browser.retry(&post, "Fresh bread", channel).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.texts(), ["Fresh bread"]);
}

#[tokio::test]
async fn a_post_that_is_taken_back_during_a_look_uploads_nothing_any_more() {
    let setup = Setup::new().await;
    let (browser, image) = (setup.browser(), id());
    upload_png(&browser, &image).await;
    let (post, request) = browser.draft_with(&image, "", &[&setup.channel]).await;
    setup.fake.next(POST, problem());
    browser.push(request.clone()).await;
    setup.wait(&post, "failed").await;
    setup.fake.take();

    let (go_on, ready) = oneshot::channel();
    setup.fake.next(APP, Reaction::Wait(ready));
    browser.push(with_id(request)).await;
    setup.fake.until(APP).await;
    browser.unschedule(&post, &setup.channel).await;
    go_on.send(None).unwrap();
    setup.wait(&post, "canceled").await;
    let other = setup.publish("Other", None).await;
    setup.wait(&other, "published").await;
    assert_eq!(setup.fake.count("POST /api/v2/media"), 0);
}
