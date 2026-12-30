//! A backup is older than what was published, and must not make Piggy publish it again.

use std::{fs::DirBuilder, os::unix::fs::DirBuilderExt};

use tokio::sync::oneshot;

use super::{
    fake::{self, Fake, Reaction},
    media::upload_png,
    publishing::{connect, kill, later, publish},
    sync::{Browser, id, with_id},
    *,
};
use crate::time::unix_now;

impl Server {
    /// Makes a backup of the database.
    pub async fn back_up(&self) -> PathBuf {
        let backup = self.data_dir.path().join("backup.db");
        let copy = backup.to_str().unwrap().to_owned();
        let work = move |conn: &mut rusqlite::Connection| conn.execute("VACUUM INTO ?1", [copy]);
        self.app.db.call(work).await.unwrap();
        backup
    }

    /// Starts again with the database of a backup, in another directory. In the old one, a connection could
    /// still write.
    pub fn restore(self, backup: PathBuf, fake: &Fake) -> Self {
        let data_dir = tempfile::tempdir().unwrap();
        let data = data_dir.path().join("data");
        DirBuilder::new().mode(0o700).create(&data).unwrap();
        std::fs::copy(backup, data.join("piggy.db")).unwrap();
        Self::open(data_dir, ORIGIN, fake.options(), MAX_RUN)
    }
}

impl Browser<'_> {
    /// Sends what the browser knows about a delivery, by a clock that is off by some seconds.
    pub async fn restore(&self, id: &str, mut delivery: Value, clock: i64) {
        delivery["id"] = id.into();
        let restore = with_id(json!({ "type": "restore_delivery", "delivery": delivery }));
        let now = (unix_now() + clock) * 1000;
        let body = json!({ "mutations": [restore], "now": now }).to_string();
        let mut response = self.send(Method::POST, "/api/sync/push", body).await;
        let answer = json_body(&mut response).await;
        assert_eq!(answer["results"][0]["error"], Value::Null);
    }
}

/// All that a browser knows about a `publish` that it sent without an answer.
pub fn sent(publish: &Value, clock: i64) -> Value {
    let request = &publish["deliveries"][0];
    json!({
        "post": publish["post"], "channel": request["channel"], "request": publish["id"],
        "state": "unknown", "requested_at": unix_now() + clock, "due_at": publish["at"],
        "published_at": null, "reminder": false, "canceling": false, "error": null, "retry_at": null,
        "url": null, "check_at": null, "remote_id": null,
        "content": { "segments": request["segments"], "settings": {} },
    })
}

fn refusal() -> Reaction {
    let error = json!({ "__typename": "InvalidInputError", "message": "No" });
    Reaction::Answer(200, &[], json!({ "data": { "createPost": error } }))
}

#[tokio::test]
async fn a_restored_backup_publishes_nothing_twice() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let publisher = server.publisher();
    let x = browser.channel("twitter").await;
    let cookie = browser.cookie.clone();
    let texts = ["Fresh bread", "Fresh cake"];
    let mut posts = Vec::new();
    for text in texts {
        posts.push(browser.draft(text, &[&x]).await);
    }
    fake.next("CreatePost", refusal());
    browser
        .push(publish(&posts[1], "Fresh cake", None, &[&x]))
        .await;
    browser.wait(&posts[1], &x, "failed").await;
    let backup = server.back_up().await;

    // After the backup, these are published. One of them had failed in the same second.
    for (post, text) in posts.iter().zip(texts) {
        browser.push(publish(post, text, None, &[&x])).await;
        browser.wait(post, &x, "scheduled").await;
    }
    let failed_at =
        "UPDATE delivery SET requested_at = (SELECT min(requested_at) FROM delivery) RETURNING 1";
    server.sql(failed_at).await;
    let known = browser.rows("delivery").await;
    kill(publisher).await;
    let server = server.restore(backup, &fake);
    server.sql(failed_at).await;
    let browser = server.browser(&cookie);
    server.publisher();
    fake.take();

    for (id, delivery) in known {
        browser.restore(&id, delivery, 0).await;
    }
    for (post, text) in posts.iter().zip(texts) {
        let (error, _) = browser.push(publish(post, text, None, &[&x])).await;
        assert!(error.is_string(), "{error}");
        browser.wait(post, &x, "scheduled").await;
    }
    // The browser knew what they are called there, so nobody has to look for them.
    assert_eq!(fake.take(), [""; 0]);
    assert_eq!(fake.texts(), texts);
}

/// The seq is the same as before the loss, so the browser does not notice it, and sends the request again.
#[tokio::test]
async fn a_request_without_an_answer_is_looked_for_after_a_loss() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let publisher = server.publisher();
    let x = browser.channel("twitter").await;
    let cookie = browser.cookie.clone();
    let post = browser.draft("Fresh bread", &[&x]).await;
    let backup = server.back_up().await;
    let mut request = publish(&post, "Fresh bread", None, &[&x]);
    browser.push(request.clone()).await;
    browser.wait(&post, &x, "scheduled").await;
    kill(publisher).await;
    let server = server.restore(backup, &fake);
    let browser = server.browser(&cookie);
    server.publisher();
    fake.take();

    request["resent"] = true.into();
    assert_eq!(browser.push(request).await.0, Value::Null);
    browser.wait(&post, &x, "scheduled").await;
    assert_eq!(fake.take(), ["CreatedPosts"]);
    assert_eq!(fake.texts(), ["Fresh bread"]);

    // It is sent if it never arrived.
    let post = browser.draft("Fresh cake", &[&x]).await;
    let mut request = publish(&post, "Fresh cake", None, &[&x]);
    request["resent"] = true.into();
    browser.push(request).await;
    browser.wait(&post, &x, "scheduled").await;
    assert_eq!(fake.take(), ["CreatedPosts", "CreatePost"]);
}

#[tokio::test]
async fn a_wrong_clock_does_not_hide_a_request_without_an_answer() {
    for clock in [-3 * 86_400, 3 * 86_400] {
        let fake = Fake::start().await;
        let server = Server::with_services(fake.options());
        let browser = connect(&server, &fake).await;
        server.publisher();
        let x = browser.channel("twitter").await;
        let post = browser.draft("Fresh bread", &[&x]).await;
        fake.next("CreatePost", refusal());
        browser
            .push(publish(&post, "Fresh bread", None, &[&x]))
            .await;
        browser.wait(&post, &x, "failed").await;
        fake.take();
        // The server lost this request, and what came of it.
        let lost = publish(&post, "Fresh bread", None, &[&x]);
        let there = fake::Post::new("there", "x1", "Fresh bread", None, "sending");
        fake.service().posts.push(there);
        browser.restore(&id(), sent(&lost, clock), clock).await;
        let delivery = browser.outcome(&post, &x).await;
        assert_ne!(delivery["state"], "failed", "{delivery}");
        assert_eq!(delivery["request"], lost["id"]);
        assert_eq!(fake.take(), ["CreatedPosts"]);
    }
}

#[tokio::test]
async fn a_post_that_can_still_go_out_is_not_forgotten() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    let later = Some(unix_now() + 3600);
    browser
        .push(publish(&post, "Fresh bread", later, &[&x]))
        .await;
    let known = browser.wait(&post, &x, "scheduled").await;
    fake.take();

    // Another device published it too, and never heard that this was refused.
    let lost = publish(&post, "Fresh bread", None, &[&x]);
    browser.restore(&id(), sent(&lost, 60), 0).await;
    let mut delivery = browser.delivery(&post, &x).await.unwrap();
    // This is all that is new.
    let doubt = delivery["doubt"].take();
    assert_eq!(
        (&doubt["key"], &doubt["due_at"]),
        (&lost["id"], &Value::Null)
    );
    assert_eq!(delivery, known);
    assert_eq!(browser.unschedule(&post, &x).await, Value::Null);
    browser.wait(&post, &x, "canceled").await;
    // If that did arrive, this would find it.
    fake.take();
    browser
        .push(publish(&post, "Fresh bread", None, &[&x]))
        .await;
    browser.wait(&post, &x, "scheduled").await;
    assert_eq!(fake.take(), ["CreatedPosts", "CreatePost"]);
}

#[tokio::test]
async fn a_request_that_the_server_remembers_is_not_restored() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    let first = publish(&post, "Fresh bread", None, &[&x]);
    for request in [&first, &publish(&post, "Fresh bread", None, &[&x])] {
        fake.next("CreatePost", refusal());
        browser.push(request.clone()).await;
        browser.wait(&post, &x, "failed").await;
    }
    let known = browser.delivery(&post, &x).await;
    fake.take();
    browser.restore(&id(), sent(&first, 60), 0).await;
    assert_eq!(browser.delivery(&post, &x).await, known);
    assert_eq!(fake.take(), [""; 0]);
}

#[tokio::test]
async fn a_scheduled_post_goes_on_after_a_backup_is_restored() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let publisher = server.publisher();
    let x = browser.channel("twitter").await;
    let cookie = browser.cookie.clone();
    let mut posts = Vec::new();
    for text in ["Fresh bread", "Fresh cake", "Fresh rolls"] {
        posts.push(browser.draft(text, &[&x]).await);
    }
    let backup = server.back_up().await;
    let at = later();
    browser
        .push(publish(&posts[0], "Fresh bread", at, &[&x]))
        .await;
    browser.wait(&posts[0], &x, "scheduled").await;
    browser
        .push(publish(&posts[1], "Fresh cake", None, &[&x]))
        .await;
    browser.wait(&posts[1], &x, "scheduled").await;
    browser
        .push(publish(&posts[2], "Fresh rolls", at, &[&x]))
        .await;
    browser.wait(&posts[2], &x, "scheduled").await;
    let known = browser.rows("delivery").await;
    kill(publisher).await;
    let server = server.restore(backup, &fake);
    let browser = server.browser(&cookie);
    server.publisher();
    fake.service().posts.pop();
    fake.take();
    // Even if the clock of the device is wrong.
    for (id, delivery) in known {
        browser.restore(&id, delivery, 86_400).await;
    }

    assert_eq!(browser.slots(&x).await, json!({ "limit": 10, "used": 2 }));
    // Piggy asks at once what became of them.
    let _events = browser.events().await;
    for post in &posts[..2] {
        let delivery = browser.wait_until(post, &x, is_asked).await;
        assert_eq!(delivery["state"], "scheduled");
        assert_eq!(delivery["error"], Value::Null);
    }
    browser.wait(&posts[2], &x, "failed").await;
    assert_eq!(fake.take(), ["Statuses", "Statuses"]);
    fake.service().posts[1].status = "sent".into();
    browser.check().await;
    browser.wait(&posts[1], &x, "published").await;
    browser.unschedule(&posts[0], &x).await;
    browser.wait(&posts[0], &x, "canceled").await;
    assert_eq!(fake.take(), ["Statuses", "Statuses", "DeletePost"]);
    assert_eq!(fake.texts(), ["Fresh cake"]);
}

fn is_asked(delivery: &Value) -> bool {
    delivery["check_at"].as_i64() > Some(unix_now())
}

#[tokio::test]
async fn a_start_asks_once_whether_posts_are_still_scheduled() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let publisher = server.publisher();
    let x = browser.channel("twitter").await;
    let cookie = browser.cookie.clone();
    let mut posts = Vec::new();
    let at = later();
    for text in ["Fresh bread", "Fresh cake", "Fresh rolls"] {
        let post = browser.draft(text, &[&x]).await;
        browser.push(publish(&post, text, at, &[&x])).await;
        browser.wait(&post, &x, "scheduled").await;
        posts.push(post);
    }
    let backup = server.back_up().await;
    browser.unschedule(&posts[0], &x).await;
    browser.wait(&posts[0], &x, "canceled").await;
    kill(publisher).await;
    let server = server.restore(backup, &fake);
    let seq = || server.app.latest_seq.borrow().unwrap();
    let before = seq();
    let browser = server.browser(&cookie);
    server.publisher();
    browser.catch_up().await;
    fake.take();

    // It asks again a little later if that does not work, and does not bother the user with it.
    fake.next("Statuses", Reaction::Answer(503, &[], json!({})));
    let _events = browser.events().await;
    for post in &posts {
        let delivery = browser.wait_until(post, &x, is_asked).await;
        assert!(delivery["check_at"].as_i64() <= Some(unix_now() + 60));
        assert_eq!(delivery["error"], Value::Null);
    }
    assert_eq!(fake.take(), ["Statuses"]);
    assert_eq!(seq(), before);

    server
        .sql("UPDATE delivery SET check_at = unixepoch() RETURNING 1")
        .await;
    server.app.publisher.wake();
    assert_eq!(
        browser.wait(&posts[0], &x, "failed").await["error"],
        "The post was deleted in Buffer, so it will not be published."
    );
    for post in &posts[1..] {
        let delivery = browser.wait(post, &x, "scheduled").await;
        assert_eq!(delivery["check_at"], at.unwrap() + 20);
    }
    // A missing post hides the others, so there is a second request without it.
    assert_eq!(fake.take(), ["Statuses", "Statuses"]);
    // Only for the one that changed, and for its slot.
    assert_eq!(seq(), before + 2);
}

#[tokio::test]
async fn a_start_without_the_account_leaves_posts_scheduled() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let publisher = server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    browser
        .push(publish(&post, "Fresh bread", later(), &[&x]))
        .await;
    browser.wait(&post, &x, "scheduled").await;
    let cookie = browser.cookie.clone();
    let path = "/api/connections/buffer";
    browser.send(Method::DELETE, path, Body::empty()).await;
    kill(publisher).await;
    let server = server.restart_with(fake.options());
    let browser = server.browser(&cookie);
    server.publisher();
    fake.take();
    let _events = browser.events().await;
    let delivery = browser.wait_until(&post, &x, is_asked).await;
    assert_eq!(delivery["state"], "scheduled");
    assert_eq!(fake.take(), [""; 0]);
}

/// Publishes a post, and restores a backup from before that. Returns the request, which the browser sends again,
/// because it got no answer.
async fn lose(server: Server, fake: &Fake, at: Option<i64>) -> (Server, String, Value) {
    let browser = connect(&server, fake).await;
    let publisher = server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    let backup = server.back_up().await;
    let mut request = publish(&post, "Fresh bread", at, &[&x]);
    browser.push(request.clone()).await;
    browser.wait(&post, &x, "scheduled").await;
    let cookie = browser.cookie.clone();
    kill(publisher).await;
    let server = server.restore(backup, fake);
    server.publisher();
    fake.take();
    request["resent"] = true.into();
    (server, cookie, request)
}

#[tokio::test]
async fn a_request_is_not_forgotten_if_the_look_for_it_fails() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let (server, cookie, request) = lose(server, &fake, None).await;
    let browser = server.browser(&cookie);
    let (post, x) = (
        request["post"].as_str().unwrap(),
        browser.channel("twitter").await,
    );
    fake.next("CreatedPosts", Reaction::Answer(503, &[], json!({})));
    browser.push(request.clone()).await;
    let delivery = browser.wait(post, &x, "unknown").await;
    let error = "Piggy does not know whether the post arrived at Buffer, and could not look for it. Buffer has a problem at the moment (503 Service Unavailable).";
    assert_eq!(delivery["error"], error);
    server
        .sql("UPDATE delivery SET check_at = unixepoch() RETURNING 1")
        .await;
    browser.check().await;
    browser.wait(post, &x, "scheduled").await;
    assert_eq!(fake.count("CreatedPosts"), 2);
    assert_eq!(fake.count("CreatePost"), 0);
}

/// A backup is often restored later than a post may wait.
#[tokio::test]
async fn a_request_that_is_too_late_is_looked_for() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let (server, cookie, mut request) = lose(server, &fake, None).await;
    let browser = server.browser(&cookie);
    let x = browser.channel("twitter").await;
    let age = |request: &mut Value| {
        request["requested_at"] = ((unix_now() - 20 * 60) * 1000).into();
    };
    age(&mut request);
    fake.service().posts[0].created_at -= 20 * 60;
    browser.push(request.clone()).await;
    let post = request["post"].as_str().unwrap();
    browser.wait(post, &x, "scheduled").await;
    assert_eq!(fake.take(), ["CreatedPosts"]);

    // This one never arrived.
    let post = browser.draft("Fresh cake", &[&x]).await;
    let mut request = publish(&post, "Fresh cake", None, &[&x]);
    request["resent"] = true.into();
    age(&mut request);
    browser.push(request).await;
    assert_eq!(
        browser.wait(&post, &x, "failed").await["error"],
        "The post is not in Buffer, so it was not published. You can publish it again."
    );
    assert_eq!(fake.take(), ["CreatedPosts"]);
}

#[tokio::test]
async fn a_request_can_be_taken_back_although_the_server_lost_it() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let (server, cookie, request) = lose(server, &fake, later()).await;
    let browser = server.browser(&cookie);
    let (post, x) = (
        request["post"].as_str().unwrap(),
        browser.channel("twitter").await,
    );
    let seen = json!({ "channel": x, "request": request["id"] });
    let unschedule = json!({ "type": "unschedule", "post": post, "deliveries": [seen] });
    browser
        .push_all(&[request.clone(), with_id(unschedule)])
        .await;
    browser.wait(post, &x, "canceled").await;
    assert_eq!(fake.take(), ["CreatedPosts", "Statuses", "DeletePost"]);
    assert_eq!(fake.texts(), [""; 0]);
}

#[tokio::test]
async fn a_request_that_comes_back_during_an_upload_counts() {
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
    let there = fake::Post::new("there", "x1", "Look", None, "sending");
    fake.service().posts.push(there);
    let lost = publish(&post, "Look", None, &[&x]);
    browser.restore(&id(), sent(&lost, 0), 0).await;
    go_on.send(None).unwrap();
    let delivery = browser.wait(&post, &x, "scheduled").await;
    assert_eq!(delivery["remote_id"], "there");
    assert_eq!(fake.take(), ["POST /uploads", "CreatedPosts"]);
}

/// Otherwise a browser that knows a higher seq might not notice that this is a backup.
#[tokio::test]
async fn a_start_changes_no_seq_for_a_post_that_waits() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    browser
        .push(publish(&post, "Fresh bread", None, &[&x]))
        .await;
    let seq = *server.app.latest_seq.borrow();
    let server = server.restart_with(fake.options());
    assert_eq!(*server.app.latest_seq.borrow(), seq);
    let doubts = "SELECT count(*) FROM delivery WHERE doubt IS NOT NULL";
    assert_eq!(server.sql(doubts).await, 1);
}
