//! Posts that Piggy publishes by itself: when they go out, and what became of them. Mastodon is a fake one here.

use tokio::{sync::oneshot, task::JoinHandle};

use super::{
    fake::{Fake, KEY, Reaction, works},
    mastodon::{OTHER_KEY, SPAM, Toot},
    media::{upload, upload_png},
    publishing::{kill, later, publish},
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
const NOWHERE: &str = "http://127.0.0.1:1/";
const NOT_THERE: &str =
    "The post is not on Mastodon, so it was not published. You can publish it again.";
const MISSED: &str = "The time that you chose has passed, and Piggy could not schedule the post before. Choose a new time.";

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
    /// Makes Piggy look for Mastodon at another address.
    async fn move_account(&self, address: &str) {
        let sql = format!(
            "UPDATE account SET login = json_set(login, '$.server', '{address}') RETURNING 1"
        );
        self.sql(&sql).await;
    }
}

/// A server that publishes to an account of the fake Mastodon.
struct Setup {
    fake: Fake,
    server: Server,
    cookie: String,
    channel: String,
    publisher: JoinHandle<()>,
}

impl Setup {
    async fn new() -> Self {
        Self::with(|_| ()).await
    }

    async fn with(change: impl Fn(&mut services::Options)) -> Self {
        let fake = Fake::start().await;
        let mut options = fake.options();
        change(&mut options);
        let server = Server::with_services(options);
        let browser = Browser::first(&server).await;
        let channel = browser.connect_mastodon(&fake, KEY).await;
        Self {
            cookie: browser.cookie,
            channel,
            publisher: server.publisher(),
            fake,
            server,
        }
    }

    fn browser(&self) -> Browser<'_> {
        self.server.browser(&self.cookie)
    }

    fn texts(&self) -> Vec<String> {
        let service = self.fake.service();
        let texts = service.mastodon.texts().into_iter();
        texts.map(str::to_owned).collect()
    }

    /// Publishes a post with one text, and returns its id.
    async fn publish(&self, text: &str, at: Option<i64>) -> String {
        let post = self.browser().draft(text, &[&self.channel]).await;
        let request = publish(&post, text, at, &[&self.channel]);
        assert_eq!(self.browser().push(request).await.0, Value::Null);
        post
    }

    /// Publishes a thread, and returns the id of the post.
    async fn publish_thread(&self, texts: &[&str]) -> String {
        self.publish_with(texts, json!({})).await
    }

    async fn publish_with(&self, texts: &[&str], settings: Value) -> String {
        let browser = self.browser();
        let post = browser.draft(texts[0], &[&self.channel]).await;
        let ids: Vec<String> = texts.iter().skip(1).map(|_| id()).collect();
        let ids = [vec![post.clone()], ids].concat();
        let segments = ids.iter().zip(texts);
        let segments: Vec<Value> = segments.map(|(id, text)| segment(id, text)).collect();
        browser
            .push(save(&post, &[segment(&post, texts[0])], &segments))
            .await;
        let choice = json!({
            "type": "save_settings", "post": post, "channel": self.channel, "settings": settings,
        });
        browser.push(with_id(choice)).await;
        let mut request = publish(&post, "", None, &[&self.channel]);
        let texts = ids.iter().zip(texts);
        let texts = texts.map(|(id, text)| json!({ "id": id, "text": text, "media": [] }));
        request["deliveries"][0]["segments"] = texts.collect();
        request["deliveries"][0]["settings"] = settings;
        assert_eq!(browser.push(request).await.0, Value::Null);
        post
    }

    async fn wait(&self, post: &str, state: &str) -> Value {
        self.browser().wait(post, &self.channel, state).await
    }

    async fn error(&self, post: &str, state: &str) -> Value {
        self.wait(post, state).await["error"].take()
    }

    /// Kills Piggy.
    async fn crash(self) -> Stopped {
        kill(self.publisher).await;
        Stopped {
            fake: self.fake,
            server: self.server,
            cookie: self.cookie,
            channel: self.channel,
        }
    }
}

/// A Piggy that does not run.
struct Stopped {
    fake: Fake,
    server: Server,
    cookie: String,
    channel: String,
}

impl Stopped {
    /// Changes when posts are due, in seconds from now.
    async fn pass_time(&self, due: i64) {
        let sql = format!(
            "UPDATE delivery SET due_at = unixepoch() + {due}, check_at = unixepoch() + {due}
             WHERE due_at IS NOT NULL RETURNING 1"
        );
        self.server.sql(&sql).await;
    }

    fn start(self) -> Setup {
        let server = self.server.restart_with(self.fake.options());
        Setup {
            publisher: server.publisher(),
            fake: self.fake,
            server,
            cookie: self.cookie,
            channel: self.channel,
        }
    }

    /// Starts again with an older database.
    fn restore(self, backup: PathBuf) -> Setup {
        let server = self.server.restore(backup, &self.fake);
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
    upload(&browser, &video, &b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom"[..]).await;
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
    let at = unix_now() + 2;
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

    // The user can stop it between two tries.
    server.move_account(NOWHERE).await;
    let post = setup.publish("Fresh cake", None).await;
    browser.wait_until(&post, channel, has_failed).await;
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
        // Certainly not from Piggy.
        (
            Toot {
                application: "Web",
                ..same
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

/// Mastodon does not list more than 40.
#[tokio::test]
async fn a_post_can_be_behind_many_others() {
    for (oldest, state) in [(0, "unknown"), (-3600, "failed")] {
        let setup = Setup::new().await;
        let answers = (0..40).map(|index| Toot {
            reply_to: Some("somebody".into()),
            created_at: unix_now() + if index == 0 { oldest } else { 0 },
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

    // It may have arrived, and Piggy only looks for it. The third one is missing in any case.
    let _browser = setup.browser().events().await;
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
        let _events = setup.browser().events().await;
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
    let keys: Vec<_> = {
        let service = setup.fake.service();
        let requests = service.requests.iter().filter(|r| r.name == POST);
        requests
            .map(|request| request.headers["idempotency-key"].clone())
            .collect()
    };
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
    for reaction in [works(), problem()] {
        setup.fake.next(TOOT, reaction);
        let post = setup.publish(SPAM, None).await;
        assert_eq!(setup.error(&post, "failed").await, dropped);
    }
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
    for status in [401, 429, 503] {
        for (text, state, error) in [
            ("Fresh bread", "published", Value::Null),
            (SPAM, "failed", NOT_THERE.into()),
        ] {
            let setup = Setup::new().await;
            setup.fake.next(TOOT, problem());
            let no_answer = Reaction::Answer(status, &[], json!({}));
            setup.fake.next(TOOT, no_answer);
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
async fn a_backup_from_before_the_due_time_publishes_a_post_once() {
    let setup = Setup::new().await;
    let post = setup.publish("Fresh bread", Some(unix_now() + 2)).await;
    let backup = setup.server.back_up().await;
    let seq = *setup.server.app.latest_seq.borrow();
    // It did not go out in the meantime, and Piggy does not have to look for it.
    let setup = setup.crash().await.restore(backup);
    assert_eq!(*setup.server.app.latest_seq.borrow(), seq);
    let doubts = "SELECT count(*) FROM delivery WHERE doubt IS NOT NULL";
    assert_eq!(setup.server.sql(doubts).await, 0);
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
    let at = Some(unix_now() + 2);
    for (index, (text, at)) in [
        ("Fresh bread", None),
        ("Fresh cake", at),
        ("Fresh rolls", at),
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
    assert!(browser.delivery(&posts[2], &setup.channel).await.is_none());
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
