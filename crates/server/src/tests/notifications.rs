//! What browsers hear about while Piggy is closed. The push service is a fake one, and the browsers here can read what it
//! gets.

use std::slice::from_ref;

use aws_lc_rs::{
    aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    agreement::{ECDH_P256, PrivateKey, UnparsedPublicKey, agree},
    hkdf::{HKDF_SHA256, KeyType, Prk, Salt},
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD as BASE64};
use tokio::task::JoinHandle;

use super::{
    backups::sent,
    direct::{NOWHERE, Setup},
    fake::{Fake, KEY, NEW_KEY, Reaction, works},
    manual::publish_by_hand,
    mastodon::Toot,
    media::upload_png,
    publishing::{connect, kill, later, publish},
    sync::{Browser, id, save, with_id},
    telegram::NEWS,
    *,
};
use crate::{delivery, notify, time::unix_now};

const PATH: &str = "/api/notifications";
const TOOT: &str = "POST /api/v1/statuses";
/// The first request of a look for a post.
const LOOK: &str = "GET /api/v1/apps/verify_credentials";
const SKEET: &str = "POST /xrpc/com.atproto.repo.applyWrites";

/// A browser at the push service.
struct Phone {
    key: PrivateKey,
    /// What the push service calls it.
    name: &'static str,
    endpoint: String,
}

const AUTH: [u8; 16] = [7; 16];

impl Phone {
    fn new(fake: &Fake, name: &'static str) -> Self {
        Self {
            key: PrivateKey::generate(&ECDH_P256).unwrap(),
            name,
            endpoint: fake.url.join(&format!("/push/{name}")).unwrap().into(),
        }
    }

    fn public_key(&self) -> Vec<u8> {
        self.key.compute_public_key().unwrap().as_ref().to_vec()
    }

    /// The way browsers write it.
    fn subscription(&self) -> Value {
        json!({
            "endpoint": self.endpoint,
            "expirationTime": null,
            "keys": { "p256dh": BASE64.encode(self.public_key()), "auth": BASE64.encode(AUTH) },
        })
    }

    /// What arrived since the last call.
    fn messages(&self, fake: &Fake) -> Vec<Value> {
        let name = format!("POST /push/{}", self.name);
        let mut service = fake.service();
        let requests = service
            .requests
            .extract_if(.., |request| request.name == name);
        requests.map(|request| self.read(&request.body)).collect()
    }

    /// RFC 8291 from the other side.
    fn read(&self, body: &[u8]) -> Value {
        let (salt, rest) = body.split_at(16);
        let (sender, record) = rest[5..].split_at(65);
        let theirs = UnparsedPublicKey::new(&ECDH_P256, sender);
        let secret = agree(&self.key, theirs, (), |secret| {
            let secret = Salt::new(HKDF_SHA256, &AUTH).extract(secret);
            let info = [b"WebPush: info\0", &self.public_key()[..], sender];
            Ok(derive(&secret, &info, 32))
        });
        let secret = Salt::new(HKDF_SHA256, salt).extract(&secret.unwrap());
        let key = derive(&secret, &[b"Content-Encoding: aes128gcm\0"], 16);
        let nonce = derive(&secret, &[b"Content-Encoding: nonce\0"], 12);
        let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key).unwrap());
        let nonce = Nonce::try_assume_unique_for_key(&nonce).unwrap();
        let mut record = record.to_vec();
        let message = key.open_in_place(nonce, Aad::empty(), &mut record).unwrap();
        let (end, message) = message.split_last().unwrap();
        assert_eq!(*end, 2);
        serde_json::from_slice(message).unwrap()
    }
}

struct Length(usize);

impl KeyType for Length {
    fn len(&self) -> usize {
        self.0
    }
}

fn derive(secret: &Prk, info: &[&[u8]], length: usize) -> Vec<u8> {
    let mut key = vec![0; length];
    let result = secret.expand(info, Length(length)).unwrap().fill(&mut key);
    result.unwrap();
    key
}

fn busy() -> Reaction {
    Reaction::Answer(503, &[], json!({}))
}

fn refusal() -> Reaction {
    Reaction::Answer(422, &[], json!({ "error": "Validation failed: No" }))
}

fn message(title: &str, body: &str, tag: &str, path: &str) -> Value {
    json!({ "title": title, "body": body, "tag": tag, "path": path })
}

fn about(post: &str, title: &str, body: &str) -> Value {
    message(title, body, post, &format!("/drafts/{post}"))
}

impl Server {
    /// Starts what notifies the user, which only `serve` does by itself.
    fn notifier(&self) -> JoinHandle<()> {
        let app = self.app.clone();
        tokio::spawn(async move { notify::run(&app).await })
    }

    /// Lets Piggy look once whether there is something to tell. Returns whether it is done with that.
    async fn tell(&self) -> bool {
        notify::tell(&self.app).await.unwrap()
    }

    /// As if all posts were an hour older. Piggy looks for those again in so many seconds that it has not found.
    async fn pass_an_hour(&self, next_look: i64) {
        let sql = format!(
            "UPDATE delivery SET requested_at = requested_at - 3600, submitted_at = submitted_at - 3600,
             check_at = iif(state = 'unknown', unixepoch() + {next_look}, check_at) RETURNING 1"
        );
        self.sql(&sql).await;
        self.app.publisher.wake();
    }
}

impl Browser<'_> {
    async fn turn_on(&self, phone: &Phone) {
        // A browser cannot do it without the key.
        self.notifications().await;
        let response = self.subscribe(&phone.subscription()).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }

    async fn subscribe(&self, subscription: &Value) -> Response<Body> {
        self.send(Method::PUT, PATH, subscription.to_string()).await
    }

    /// The key of Piggy, and the address that it has of this browser.
    async fn notifications(&self) -> (String, Value) {
        let mut response = self.send(Method::GET, PATH, Body::empty()).await;
        assert_eq!(response.status(), StatusCode::OK);
        let mut status = json_body(&mut response).await;
        let key = status["key"].as_str().unwrap().to_owned();
        (key, status["endpoint"].take())
    }
}

impl Setup {
    /// The phone of the user, which has notifications.
    async fn phone(&self) -> Phone {
        let phone = Phone::new(&self.fake, "phone");
        self.browser().turn_on(&phone).await;
        phone
    }

    /// What arrives on the phone if Piggy looks now.
    async fn told(&self, phone: &Phone) -> Vec<Value> {
        assert!(self.server.tell().await);
        phone.messages(&self.fake)
    }

    /// Lets Mastodon refuse a post, and returns its id.
    async fn refuse(&self, text: &str) -> String {
        self.fake.next(TOOT, refusal());
        let post = self.publish(text, None).await;
        self.wait(&post, "failed").await;
        post
    }
}

async fn mastodon() -> Setup {
    let connect =
        async |browser: &Browser<'_>, fake: &Fake| browser.connect_mastodon(fake, KEY).await;
    Setup::connect(|_| (), connect).await
}

#[tokio::test]
async fn a_problem_is_told_once_and_only_to_the_browser() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let (key, _) = setup.browser().notifications().await;
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);

    let text = "Fresh\n\ncake";
    let post = setup.refuse(text).await;
    assert!(setup.server.tell().await);
    let request = setup.fake.service().requests.last().unwrap().clone();
    assert_eq!(request.headers["content-encoding"], "aes128gcm");
    assert_eq!(request.headers["ttl"], "86400");
    assert_eq!(request.headers["urgency"], "high");
    let sender = request.headers["authorization"].to_str().unwrap();
    assert!(sender.starts_with("vapid t=ey") && sender.ends_with(&format!(", k={key}")));
    let news = about(&post, "Not published on Mastodon", "Fresh cake");
    assert_eq!(phone.messages(&setup.fake), from_ref(&news));
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);

    let setup = setup.crash().await.start();
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);

    // The same problem again is a new one.
    setup.fake.next(TOOT, refusal());
    let browser = setup.browser();
    browser.retry(&post, text, &setup.channel).await;
    setup.wait(&post, "failed").await;
    assert_eq!(setup.told(&phone).await, [news]);
}

#[tokio::test]
async fn everything_that_needs_the_user_is_told() {
    // A post that was due while Piggy was stopped.
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let post = setup.publish("Fresh bread", later()).await;
    let stopped = setup.crash().await;
    stopped.pass_time(-16 * 60).await;
    let setup = stopped.start();
    setup.wait(&post, "failed").await;
    let news = about(&post, "Not published on Mastodon", "Fresh bread");
    assert_eq!(setup.told(&phone).await, [news]);

    // A thread that stopped after its first post.
    setup.fake.next(TOOT, works());
    setup.fake.next(TOOT, refusal());
    let post = setup.publish_thread(&["One", "Two"]).await;
    let has_stopped = |delivery: &Value| !delivery["error"].is_null();
    let browser = setup.browser();
    browser.wait_until(&post, &setup.channel, has_stopped).await;
    let news = about(&post, "Published in part on Mastodon", "One");
    assert_eq!(setup.told(&phone).await, [news]);

    // Telegram does not say what became of a post.
    let setup = Setup::telegram(NEWS).await;
    let phone = setup.phone().await;
    setup.fake.next("POST sendMessage", busy());
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "unknown").await;
    let news = about(&post, "Maybe not published on Telegram", "Fresh bread");
    assert_eq!(setup.told(&phone).await, [news]);
    // The answer of the user is no news for them.
    let browser = setup.browser();
    browser.resolve(&post, &setup.channel, false).await;
    setup.wait(&post, "failed").await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
}

#[tokio::test]
async fn a_post_without_text_is_called_after_its_image() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let browser = setup.browser();
    for (alt_text, body) in [("", "No text"), ("The red\nbarn", "The red barn")] {
        let image = id();
        upload_png(&browser, &image).await;
        let (post, mut request) = browser
            .draft_with(&image, alt_text, &[&setup.channel])
            .await;
        let [before, after] =
            ["Look", ""].map(|text| json!({ "id": post, "text": text, "media_ids": [image] }));
        browser.push(save(&post, &[before], &[after])).await;
        request["deliveries"][0]["segments"][0]["text"] = "".into();
        setup.fake.next(TOOT, refusal());
        assert_eq!(browser.push(request).await.0, Value::Null);
        setup.wait(&post, "failed").await;
        let news = about(&post, "Not published on Mastodon", body);
        assert_eq!(setup.told(&phone).await, [news]);
    }
}

#[tokio::test]
async fn the_user_hears_once_that_it_is_time_to_post() {
    let connect =
        async |browser: &Browser<'_>, _: &Fake| browser.add_manual("linkedin", "Bakery").await;
    let setup = Setup::connect(|_| (), connect).await;
    let phone = setup.phone().await;
    let browser = setup.browser();
    let x = browser.add_manual("x", "Bakery").await;
    let post = browser.draft("Fresh bread", &[&setup.channel, &x]).await;
    let request = publish_by_hand(&post, "Fresh bread", later(), &[&setup.channel, &x]);
    browser.push(request).await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);

    // It is due right after the user has scheduled it. A page is still open, but they can be gone.
    let page = browser.events().await;
    setup.make_due().await;
    setup.wait(&post, "unknown").await;
    browser.wait(&post, &x, "unknown").await;
    let news = about(&post, "Time to post on LinkedIn and X", "Fresh bread");
    assert_eq!(setup.told(&phone).await, [news]);
    // Who wants to post it now sees it there.
    let now = browser.draft("Fresh cake", &[&x]).await;
    let request = publish_by_hand(&now, "Fresh cake", None, &[&x]);
    browser.push(request).await;
    browser.wait(&now, &x, "unknown").await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
    // Also if it was scheduled before.
    let moved = browser.draft("Fresh pie", &[&x]).await;
    let request = publish_by_hand(&moved, "Fresh pie", later(), &[&x]);
    browser.push(request).await;
    let mut request = browser.new_time(&moved, &[&x], 0).await;
    request["at"] = Value::Null;
    assert_eq!(browser.push(request).await.0, Value::Null);
    browser.wait(&moved, &x, "unknown").await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
    drop(page);
    let setup = setup.crash().await.start();
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
    // What the user says is no news for them.
    let browser = setup.browser();
    browser.resolve(&post, &setup.channel, true).await;
    browser.unschedule(&post, &x).await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);

    // A backup only has the draft of the next post. When a browser brings back the rest, its time has passed.
    let post = browser.draft("Fresh rolls", &[&setup.channel]).await;
    let backup = setup.server.back_up().await;
    let request = publish_by_hand(&post, "Fresh rolls", later(), &[&setup.channel]);
    browser.push(request).await;
    let (row, mut known) = setup.known(&post).await;
    known["due_at"] = (unix_now() - 3600).into();
    let setup = setup.crash().await.restore(backup);
    setup.browser().restore(&row, known, 0).await;
    setup.wait(&post, "unknown").await;
    let news = about(&post, "Time to post on LinkedIn", "Fresh rolls");
    assert_eq!(setup.told(&phone).await, [news]);
}

#[tokio::test]
async fn nobody_is_asked_to_post_what_they_have_taken_back() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let post = setup.browser().draft("Fresh bread", &[]).await;
    let backup = setup.server.back_up().await;
    let x = setup.browser().add_manual("x", "Bakery").await;
    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    let request = publish_by_hand(&post, "Fresh bread", None, &[&x]);
    browser.restore(&id(), sent(&request, 0), 0).await;
    browser.unschedule(&post, &x).await;
    // Meanwhile, Piggy waits for Mastodon.
    setup.fake.next(TOOT, busy());
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(LOOK, Reaction::Wait(ready));
    setup.publish("Fresh cake", None).await;
    setup.fake.until(LOOK).await;
    browser.add_manual("x", "Bakery").await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
    go_on.send(None).unwrap();
    browser.wait(&post, &x, "canceled").await;
}

#[tokio::test]
async fn several_channels_of_a_post_make_one_message() {
    let setup = Setup::bluesky().await;
    let phone = setup.phone().await;
    let browser = setup.browser();
    let mastodon = browser.connect_mastodon(&setup.fake, KEY).await;
    let channels = [setup.channel.as_str(), &mastodon];
    setup.fake.next(SKEET, refusal());
    setup.fake.next(TOOT, refusal());
    let post = browser.draft("Fresh bread", &channels).await;
    let request = publish(&post, "Fresh bread", None, &channels);
    browser.push(request).await;
    for channel in channels {
        browser.wait(&post, channel, "failed").await;
    }
    let news = about(
        &post,
        "Not published on Bluesky and Mastodon",
        "Fresh bread",
    );
    assert_eq!(setup.told(&phone).await, [news]);
}

#[tokio::test]
async fn an_account_that_lost_its_login_is_one_problem() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let browser = setup.browser();
    let posts = [
        setup.publish("Fresh bread", later()).await,
        setup.publish("Fresh cake", later()).await,
    ];
    let gone = || Reaction::Answer(401, &[], json!({}));
    let lose_login = async || {
        setup.fake.next(TOOT, gone());
        let post = setup.publish("Fresh rolls", None).await;
        setup.wait(&post, "failed").await;
        about(&post, "Not published on Mastodon", "Fresh rolls")
    };
    let news = message(
        "2 scheduled posts will not go out on Mastodon",
        "Mastodon does not accept the access token any more. Replace it in the settings of Piggy.",
        &setup.channel,
        "/settings",
    );
    let post = lose_login().await;
    assert_eq!(setup.told(&phone).await, [news.clone(), post]);

    browser.connect_mastodon(&setup.fake, NEW_KEY).await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
    let post = lose_login().await;
    assert_eq!(setup.told(&phone).await, [news, post]);
    // That they really did not go out, the user can guess.
    setup.make_due().await;
    for post in &posts {
        setup.wait(post, "failed").await;
    }
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
}

/// The user has repaired the account, and thinks that the post goes out.
#[tokio::test]
async fn what_goes_wrong_after_that_is_another_problem() {
    let gone = || Reaction::Answer(401, &[], json!({}));
    for problem in [refusal(), gone()] {
        let setup = mastodon().await;
        let phone = setup.phone().await;
        let post = setup.publish("Fresh bread", later()).await;
        setup.fake.next(TOOT, gone());
        let other = setup.publish("Fresh cake", None).await;
        setup.wait(&other, "failed").await;
        assert_eq!(setup.told(&phone).await.len(), 2);
        // Before Piggy looks again what is wrong.
        setup.browser().connect_mastodon(&setup.fake, NEW_KEY).await;
        setup.fake.next(TOOT, problem);
        setup.make_due().await;
        setup.wait(&post, "failed").await;
        let news = about(&post, "Not published on Mastodon", "Fresh bread");
        assert_eq!(setup.told(&phone).await, [news]);
    }
}

#[tokio::test]
async fn what_is_over_while_notifications_are_off_can_come_back() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let browser = setup.browser();
    setup.publish("Fresh bread", later()).await;
    let lose_login = async || {
        setup.fake.next(TOOT, Reaction::Answer(401, &[], json!({})));
        let post = setup.publish("Fresh cake", None).await;
        setup.wait(&post, "failed").await;
        let told = setup.told(&phone).await;
        told.first().map(|news| news["title"].clone())
    };
    let news = Some(json!("A scheduled post will not go out on Mastodon"));
    assert_eq!(lose_login().await, news);
    browser.send(Method::DELETE, PATH, Body::empty()).await;
    browser.connect_mastodon(&setup.fake, NEW_KEY).await;
    browser.turn_on(&phone).await;
    assert_eq!(lose_login().await, news);
}

/// The settings say it already.
#[tokio::test]
async fn what_the_user_does_to_an_account_is_no_news() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let browser = setup.browser();
    setup.publish("Fresh bread", later()).await;
    let gone = Reaction::Answer(401, &[], json!({}));
    setup.fake.next("GET /api/v2/instance", gone);
    browser.refresh_account(&setup.channel).await;
    let state = browser.channel_data(&setup.channel).await["state"].take();
    assert_eq!(state, "reconnect");
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);

    // Piggy stops looking for a post because of that.
    browser.connect_mastodon(&setup.fake, NEW_KEY).await;
    setup.fake.next(TOOT, busy());
    setup.fake.next(LOOK, busy());
    let post = setup.publish("Fresh cake", None).await;
    let has_looked = |delivery: &Value| delivery["check_at"].as_i64() > Some(unix_now() + 30);
    browser.wait_until(&post, &setup.channel, has_looked).await;
    browser.remove_account(&setup.channel).await;
    browser.check().await;
    let has_given_up = |delivery: &Value| delivery["check_at"].is_null();
    browser
        .wait_until(&post, &setup.channel, has_given_up)
        .await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
}

#[tokio::test]
async fn what_the_user_knows_is_no_news() {
    let setup = mastodon().await;
    let browser = setup.browser();
    // They are on the page where somebody turns notifications on.
    setup.refuse("Old bread").await;
    let phone = setup.phone().await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);

    // Whoever presses the button sees what happens.
    let page = browser.events().await;
    setup.refuse("Fresh bread").await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
    // But not hours later.
    setup.fake.next(TOOT, refusal());
    let post = setup.publish("Fresh cake", later()).await;
    let sql = "UPDATE delivery SET requested_at = requested_at - 3600 RETURNING 1";
    setup.server.sql(sql).await;
    setup.make_due().await;
    setup.wait(&post, "failed").await;
    let news = about(&post, "Not published on Mastodon", "Fresh cake");
    assert_eq!(setup.told(&phone).await, [news]);
    drop(page);

    // A browser was offline, and its request comes too late.
    let post = setup.publish("Late bread", Some(unix_now() - 3600)).await;
    setup.wait(&post, "failed").await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);

    // The user does not want it on this channel any more.
    let post = setup.refuse("Fresh bread").await;
    let out =
        json!({ "type": "save_channels", "post": post, "add": [], "remove": [setup.channel] });
    browser.push(with_id(out)).await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);

    // Piggy goes on with it by itself.
    setup.server.move_account(NOWHERE).await;
    let post = setup.publish("Fresh bread", None).await;
    let waits = |delivery: &Value| delivery["state"] == "pending" && !delivery["error"].is_null();
    browser.wait_until(&post, &setup.channel, waits).await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
}

/// It is another request, but not another problem.
#[tokio::test]
async fn a_new_time_is_only_news_if_it_comes_too_late() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let at = unix_now() + 7200;
    let post = setup.refuse("Fresh bread").await;
    let news = about(&post, "Not published on Mastodon", "Fresh bread");
    assert_eq!(setup.told(&phone).await, from_ref(&news));
    let again = publish(&post, "Fresh bread", later(), &[&setup.channel]);
    setup.browser().push(again).await;
    assert_eq!(setup.reschedule(&post, at).await, Value::Null);
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
    setup.fake.next(TOOT, refusal());
    setup.make_due().await;
    setup.wait(&post, "failed").await;
    assert_eq!(setup.told(&phone).await, [news]);

    // The user counts on a post that was scheduled before.
    let post = setup.publish("Fresh cake", later()).await;
    let late = unix_now() - 3600;
    assert_eq!(setup.reschedule(&post, late).await, Value::Null);
    let news = about(&post, "Not published on Mastodon", "Fresh cake");
    assert_eq!(setup.told(&phone).await, [news]);

    // They have heard already that this one will not go out.
    let post = setup.publish("Fresh rolls", later()).await;
    let gone = Reaction::Answer(401, &[], json!({}));
    setup.fake.next(TOOT, gone);
    let other = setup.publish("Rye bread", None).await;
    setup.wait(&other, "failed").await;
    assert_eq!(setup.told(&phone).await.len(), 2);
    assert_eq!(setup.reschedule(&post, at).await, Value::Null);
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
    setup.make_due().await;
    setup.wait(&post, "failed").await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
}

#[tokio::test]
async fn a_message_waits_until_a_push_service_can_be_reached() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let post = setup.refuse("Fresh bread").await;
    setup.fake.next("POST /push/", busy());
    assert!(!setup.server.tell().await);
    phone.messages(&setup.fake);
    let news = about(&post, "Not published on Mastodon", "Fresh bread");
    assert_eq!(setup.told(&phone).await, [news]);

    // It is over by then.
    let post = setup.refuse("Fresh cake").await;
    setup.fake.next("POST /push/", busy());
    assert!(!setup.server.tell().await);
    phone.messages(&setup.fake);
    let browser = setup.browser();
    browser.retry(&post, "Fresh cake", &setup.channel).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
}

#[tokio::test]
async fn a_message_that_no_push_service_takes_waits_alone() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let posts = [setup.refuse("One").await, setup.refuse("Two").await];
    let news = |index: usize, text| about(&posts[index], "Not published on Mastodon", text);
    setup.fake.next("POST /push/", works());
    let limit = Reaction::Answer(429, &[], json!({}));
    setup.fake.next("POST /push/", limit);
    assert!(!setup.server.tell().await);
    assert_eq!(
        phone.messages(&setup.fake),
        [news(0, "One"), news(1, "Two")]
    );
    // Only the second one was not taken.
    assert_eq!(setup.told(&phone).await, [news(1, "Two")]);
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
}

/// A push service can take its time, and the other messages wait for it.
#[tokio::test]
async fn a_message_that_has_waited_is_still_right() {
    let setup = mastodon().await;
    let browser = setup.browser();
    let other = Browser::sign_in(&setup.server).await;
    let [phone, laptop] = ["phone", "laptop"].map(|name| Phone::new(&setup.fake, name));
    browser.turn_on(&phone).await;
    other.turn_on(&laptop).await;
    let first = setup.refuse("One").await;
    let solved = setup.refuse("Two").await;
    let last = setup.refuse("Three").await;
    let (go_on, ready) = oneshot::channel();
    setup.fake.next("POST /push/phone", Reaction::Wait(ready));
    let meanwhile = async {
        setup.fake.until("POST /push/phone").await;
        // Nobody waits for the push service of another browser.
        setup.fake.until("POST /push/laptop").await;
        other
            .send(Method::DELETE, "/api/session", Body::empty())
            .await;
        browser.retry(&solved, "Two", &setup.channel).await;
        setup.wait(&solved, "published").await;
        go_on.send(None).unwrap();
    };
    assert!(tokio::join!(setup.server.tell(), meanwhile).0);
    let news = |post: &str, text| about(post, "Not published on Mastodon", text);
    let first = news(&first, "One");
    assert_eq!(laptop.messages(&setup.fake), from_ref(&first));
    assert_eq!(phone.messages(&setup.fake), [first, news(&last, "Three")]);
}

#[tokio::test]
async fn a_post_that_piggy_cannot_find_for_an_hour_is_told() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    setup.fake.next(TOOT, busy());
    setup.fake.next(LOOK, busy());
    let post = setup.publish("Fresh bread", None).await;
    let browser = setup.browser();
    // In seconds from now.
    let looks_again = async |after: i64| {
        let is_it = |delivery: &Value| delivery["check_at"].as_i64() > Some(unix_now() + after);
        browser.wait_until(&post, &setup.channel, is_it).await
    };
    looks_again(30).await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);

    // It was stopped for an hour, and looks in a moment.
    setup.server.pass_an_hour(30).await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);

    let news = about(&post, "Maybe not published on Mastodon", "Fresh bread");
    for told in [vec![news], vec![]] {
        setup.fake.next(LOOK, busy());
        setup.server.pass_an_hour(0).await;
        assert_eq!(looks_again(1_000).await["state"], "unknown");
        assert_eq!(setup.told(&phone).await, told);
    }
    // Now the user can publish it again.
    setup.server.pass_an_hour(0).await;
    setup.wait(&post, "failed").await;
    let news = about(&post, "Not published on Mastodon", "Fresh bread");
    assert_eq!(setup.told(&phone).await, [news]);
}

/// Nothing happens in the meantime that could tell it later.
#[tokio::test]
async fn a_network_that_takes_no_questions_for_hours_is_told_at_once() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    setup.fake.next(TOOT, busy());
    let limit = Reaction::Answer(429, &[("Retry-After", "36000")], json!({}));
    setup.fake.next(LOOK, limit);
    let post = setup.publish("Fresh bread", None).await;
    let waits = |delivery: &Value| delivery["check_at"].as_i64() > Some(unix_now() + 30_000);
    setup
        .browser()
        .wait_until(&post, &setup.channel, waits)
        .await;
    let news = about(&post, "Maybe not published on Mastodon", "Fresh bread");
    assert_eq!(setup.told(&phone).await, [news]);
}

#[tokio::test]
async fn a_service_that_does_not_accept_the_key_any_more_hides_no_problem() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let phone = Phone::new(&fake, "phone");
    browser.turn_on(&phone).await;
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    let gone = || Reaction::Answer(401, &[], json!({}));
    fake.next("CreatePost", busy());
    fake.next("CreatedPosts", gone());
    browser
        .push(publish(&post, "Fresh bread", None, &[&x]))
        .await;
    browser.wait(&post, &x, "unknown").await;
    fake.until("CreatedPosts").await;
    fake.next("CreatedPosts", gone());
    server.pass_an_hour(0).await;
    let looks_later = |delivery: &Value| delivery["check_at"].as_i64() > Some(unix_now() + 1_000);
    browser.wait_until(&post, &x, looks_later).await;
    assert!(server.tell().await);
    let news = about(&post, "Maybe not published on X", "Fresh bread");
    assert_eq!(phone.messages(&fake), [news]);
}

#[tokio::test]
async fn another_look_that_finds_the_same_is_no_news() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let browser = setup.browser();
    // The user writes something in the app at the same time.
    let other = Toot::new("other", "Good morning");
    setup.fake.service().mastodon.toots.push(other);
    setup.fake.next(TOOT, busy());
    let post = setup.publish("Fresh bread", None).await;
    let is_clear =
        |delivery: &Value| delivery["state"] == "unknown" && delivery["check_at"].is_null();
    browser.wait_until(&post, &setup.channel, is_clear).await;
    let news = about(&post, "Maybe not published on Mastodon", "Fresh bread");
    assert_eq!(setup.told(&phone).await, [news]);

    setup.fake.next(LOOK, busy());
    browser.check().await;
    assert!(!is_clear(&setup.wait(&post, "unknown").await));
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
    browser.check().await;
    browser.wait_until(&post, &setup.channel, is_clear).await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
}

#[tokio::test]
async fn an_answer_of_the_user_is_no_news() {
    let setup = Setup::telegram(NEWS).await;
    let phone = setup.phone().await;
    setup.fake.next("POST sendMessage", busy());
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "unknown").await;
    // Before Piggy has told them.
    setup.browser().resolve(&post, &setup.channel, false).await;
    setup.wait(&post, "failed").await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
}

#[tokio::test]
async fn a_message_that_nobody_took_does_not_take_back_an_answer() {
    let setup = Setup::telegram(NEWS).await;
    let phone = setup.phone().await;
    setup.fake.next("POST sendMessage", busy());
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "unknown").await;
    let (go_on, ready) = oneshot::channel();
    setup.fake.next("POST /push/phone", Reaction::Wait(ready));
    let meanwhile = async {
        setup.fake.until("POST /push/phone").await;
        setup.browser().resolve(&post, &setup.channel, false).await;
        setup.wait(&post, "failed").await;
        go_on.send(Some(busy())).unwrap();
    };
    assert!(!tokio::join!(setup.server.tell(), meanwhile).0);
    let news = about(&post, "Maybe not published on Telegram", "Fresh bread");
    assert_eq!(phone.messages(&setup.fake), [news]);
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
}

#[tokio::test]
async fn a_save_only_looks_at_what_it_changes() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let post = setup.refuse("Fresh bread").await;
    setup.publish("Fresh cake", later()).await;
    let troubled = async || {
        let read = |conn: &mut rusqlite::Connection| delivery::troubled(conn);
        setup.server.app.db.call(read).await.unwrap().len()
    };
    // There can be hundreds that wait for an account that works.
    assert_eq!(troubled().await, 1);
    setup
        .browser()
        .draft("Fresh rolls", &[&setup.channel])
        .await;
    let news = about(&post, "Not published on Mastodon", "Fresh bread");
    assert_eq!(setup.told(&phone).await, [news]);
    let gone = Reaction::Answer(401, &[], json!({}));
    setup.fake.next("GET /api/v2/instance", gone);
    setup.browser().refresh_account(&setup.channel).await;
    assert_eq!(troubled().await, 2);
}

#[tokio::test]
async fn messages_go_out_by_themselves_and_hold_up_nothing() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let notifier = setup.server.notifier();
    setup.fake.next("POST /push/", busy());
    let (_never, ready) = oneshot::channel();
    setup.fake.next("POST /push/", Reaction::Wait(ready));
    let post = setup.refuse("Fresh bread").await;
    // It tries again after a while, and that time, the push service does not answer.
    let news = about(&post, "Not published on Mastodon", "Fresh bread");
    for _ in 0..2 {
        setup.fake.until("POST /push/phone").await;
        assert_eq!(phone.messages(&setup.fake), from_ref(&news));
    }
    let post = setup.publish("Fresh cake", None).await;
    setup.wait(&post, "published").await;

    // Nobody knows whether it arrived, so it does not go out again after a crash.
    kill(notifier).await;
    let setup = setup.crash().await.start();
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
}

#[tokio::test]
async fn a_browser_that_is_gone_is_forgotten() {
    let setup = mastodon().await;
    let phone = setup.phone().await;
    let other = Browser::sign_in(&setup.server).await;
    let laptop = Phone::new(&setup.fake, "laptop");
    other.turn_on(&laptop).await;
    for status in [404, 410] {
        setup.browser().turn_on(&phone).await;
        let gone = Reaction::Answer(status, &[], json!({}));
        setup.fake.next("POST /push/phone", gone);
        let post = setup.refuse("Fresh bread").await;
        let news = about(&post, "Not published on Mastodon", "Fresh bread");
        assert_eq!(setup.told(&laptop).await, [news]);
        assert_eq!(setup.browser().notifications().await.1, Value::Null);
        assert_eq!(other.notifications().await.1, laptop.endpoint);
    }
}

#[tokio::test]
async fn notifications_end_with_the_session() {
    let setup = mastodon().await;
    let laptop = setup.browser();
    laptop.turn_on(&Phone::new(&setup.fake, "laptop")).await;
    let phone = Phone::new(&setup.fake, "phone");
    let sign_in = async || {
        let browser = Browser::sign_in(&setup.server).await;
        browser.turn_on(&phone).await;
        browser
    };
    let count = "SELECT count(*) FROM subscription";

    let browser = sign_in().await;
    browser.send(Method::DELETE, PATH, Body::empty()).await;
    assert_eq!(browser.notifications().await.1, Value::Null);
    assert_eq!(setup.server.sql(count).await, 1);

    let path = "/api/session";
    let browser = sign_in().await;
    browser.send(Method::DELETE, path, Body::empty()).await;
    assert_eq!(setup.server.sql(count).await, 1);
    // Who has signed out does not get them.
    let stranger = browser.subscribe(&phone.subscription()).await;
    assert_eq!(stranger.status(), StatusCode::UNAUTHORIZED);

    sign_in().await;
    laptop.change_password(PASSWORD, NEW_PASSWORD).await;
    assert_eq!(setup.server.sql(count).await, 1);
    laptop.change_password(NEW_PASSWORD, PASSWORD).await;

    sign_in().await;
    let expire = "UPDATE session SET expires_at = unixepoch()
        WHERE token_hash = (SELECT token_hash FROM subscription WHERE endpoint LIKE '%phone')
        RETURNING 1";
    setup.server.sql(expire).await;
    setup.refuse("Fresh bread").await;
    assert_eq!(setup.told(&phone).await, [Value::Null; 0]);
    assert_eq!(setup.fake.count("POST /push/laptop"), 1);

    // The same browser after another sign-in is not a second one.
    sign_in().await;
    sign_in().await;
    assert_eq!(setup.server.sql(count).await, 2);
}

#[tokio::test]
async fn only_so_many_browsers_get_messages() {
    let fake = Fake::start().await;
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k"];
    for (index, name) in names.into_iter().enumerate() {
        let browser = Browser::sign_in(&server).await;
        browser.turn_on(&Phone::new(&fake, name)).await;
        // The later ones were used later.
        let sql = format!(
            "UPDATE session SET expires_at = expires_at - 1000 + {index} WHERE token_hash =
                (SELECT token_hash FROM subscription WHERE endpoint LIKE '%/{name}') RETURNING 1"
        );
        server.sql(&sql).await;
    }
    let first = "SELECT min(endpoint) LIKE '%/b' AND count(*) = 10 FROM subscription";
    assert_eq!(server.sql(first).await, 1);

    let phone = Phone::new(&fake, "phone");
    for (field, value) in [
        ("endpoint", json!("http://push.example.net/1")),
        ("endpoint", json!("https://push.example.net/1".repeat(400))),
        (
            "keys",
            json!({ "p256dh": "AAAA", "auth": BASE64.encode(AUTH) }),
        ),
        ("keys", json!({})),
    ] {
        let mut subscription = phone.subscription();
        subscription[field] = value;
        let response = browser.subscribe(&subscription).await;
        assert!(response.status().is_client_error(), "{subscription}");
    }
    assert_eq!(server.sql(first).await, 1);
}

/// Browsers accept messages only from the key that they turned them on for.
#[tokio::test]
async fn piggy_keeps_its_key() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let (key, endpoint) = browser.notifications().await;
    assert_eq!(BASE64.decode(&key).unwrap().len(), 65);
    assert_eq!(endpoint, Value::Null);
    let other = Browser::sign_in(&server).await;
    assert_eq!(other.notifications().await.0, key);
    let cookie = browser.cookie;
    let server = server.restart();
    assert_eq!(server.browser(&cookie).notifications().await.0, key);
}
