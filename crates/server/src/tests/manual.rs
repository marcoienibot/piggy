//! Channels where the user publishes by hand. Piggy sends nothing there, and waits for what they say.

use tokio::sync::oneshot;

use super::{
    backups::sent,
    direct::Setup,
    fake::{Fake, KEY, Reaction},
    publishing::{later, publish},
    sync::{Browser, id, save, segment, with_id},
    *,
};
use crate::time::unix_now;

const PAGE: &str = "https://www.linkedin.com/feed/update/1";

/// Publishes a post with one text to manual channels, the way the web app does.
pub fn publish_by_hand(post: &str, text: &str, at: Option<i64>, channels: &[&str]) -> Value {
    let mut request = publish(post, text, at, channels);
    for delivery in request["deliveries"].as_array_mut().unwrap() {
        delivery["reminder"] = true.into();
    }
    request
}

/// What a device says that knows the post by the first of these requests, and had the others before.
fn posted(post: &str, channel: &str, requests: &[&Value]) -> Value {
    with_id(json!({
        "type": "resolve_delivery", "post": post, "channel": channel, "request": requests[0],
        "earlier": requests[1..], "published": true, "url": PAGE,
        "requested_at": unix_now() * 1000,
    }))
}

impl Browser<'_> {
    /// Returns the id of the channel.
    pub async fn add_manual(&self, network: &str, name: &str) -> String {
        let mut response = self.try_manual(network, name).await;
        assert_eq!(response.status(), StatusCode::OK);
        let added = json_body(&mut response).await;
        added["channel"].as_str().unwrap().to_owned()
    }

    async fn try_manual(&self, network: &str, name: &str) -> Response<Body> {
        let body = json!({ "network": network, "name": name }).to_string();
        self.send(Method::POST, "/api/channels", body).await
    }

    async fn remove_manual(&self, channel: &str) -> StatusCode {
        let path = format!("/api/channels/{channel}");
        let response = self.send(Method::DELETE, &path, Body::empty()).await;
        response.status()
    }

    /// What the user says about a post, as a device sends it that heard it so many seconds ago.
    async fn say_posted(&self, post: &str, channel: &str, url: Value, seconds: i64) -> Value {
        let delivery = self.delivery(post, channel).await.unwrap();
        let mut answer = posted(post, channel, &[&delivery["request"]]);
        answer["url"] = url;
        answer["requested_at"] = ((unix_now() - seconds) * 1000).into();
        self.push(answer).await.0
    }

    async fn data_of(&self, channel: &str) -> Value {
        let mut channels = self.rows("channel").await.into_iter();
        channels.find(|(id, _)| id == channel).unwrap().1
    }
}

impl Setup {
    /// With one manual channel, which is on LinkedIn.
    async fn manual() -> Self {
        let connect =
            async |browser: &Browser<'_>, _: &Fake| browser.add_manual("linkedin", "Bakery").await;
        Self::connect(|_| (), connect).await
    }

    async fn publish_by_hand(&self, text: &str, at: Option<i64>) -> String {
        let post = self.browser().draft(text, &[&self.channel]).await;
        self.publish_again(&post, text, at).await;
        post
    }

    /// The id of a delivery, and what a browser knows of it.
    pub async fn known(&self, post: &str) -> (String, Value) {
        let known = self.browser().delivery(post, &self.channel).await.unwrap();
        let mut rows = self.browser().rows("delivery").await.into_iter();
        rows.find(|(_, data)| *data == known).unwrap()
    }

    async fn publish_again(&self, post: &str, text: &str, at: Option<i64>) {
        let request = publish_by_hand(post, text, at, &[&self.channel]);
        assert_eq!(self.browser().push(request).await.0, Value::Null);
    }

    /// Waits until Piggy asks the user to publish a post.
    async fn asked(&self, post: &str) -> Value {
        // After a backup was restored, there is an error until Piggy has looked at it.
        let waits =
            |delivery: &Value| delivery["state"] == "unknown" && delivery["error"].is_null();
        let browser = self.browser();
        let delivery = browser.wait_until(post, &self.channel, waits).await;
        for nothing in ["check_at", "published_at", "retry_at", "doubt"] {
            assert_eq!(delivery[nothing], Value::Null, "{nothing}");
        }
        delivery
    }
}

#[tokio::test]
async fn a_post_waits_for_its_time_and_then_for_the_user() {
    let setup = Setup::manual().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    let post = setup.publish_by_hand("Fresh bread", later()).await;
    setup.server.app.publisher.wake();
    let delivery = setup.wait(&post, "pending").await;
    assert_eq!(delivery["reminder"], true);
    setup.make_due().await;
    setup.asked(&post).await;

    assert_eq!(
        browser.say_posted(&post, channel, PAGE.into(), 0).await,
        Value::Null
    );
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["url"], PAGE);
    assert_eq!(delivery["error"], Value::Null);
    assert!(delivery["published_at"].as_i64() >= Some(unix_now() - 5));
    // Another device says it too.
    let error = browser.say_posted(&post, channel, Value::Null, 0).await;
    assert_eq!(error, "Piggy knows by now what became of this post.");
    assert_eq!(setup.wait(&post, "published").await["url"], PAGE);
    // Nothing of this was sent to anybody.
    assert_eq!(setup.fake.take(), [""; 0]);
}

#[tokio::test]
async fn a_post_for_now_goes_out_everywhere_else() {
    let setup = Setup::manual().await;
    let (browser, manual) = (setup.browser(), &setup.channel);
    let mastodon = browser.connect_mastodon(&setup.fake, KEY).await;
    let channels = [manual.as_str(), &mastodon];
    let post = browser.draft("Fresh bread", &channels).await;
    let mut request = publish(&post, "Fresh bread", None, &channels);
    let settings = json!({ "firstComment": "Recipe: example.com" });
    let choice = json!({
        "type": "save_settings", "post": post, "channel": manual, "settings": settings,
    });
    browser.push(with_id(choice)).await;
    request["deliveries"][0]["reminder"] = true.into();
    request["deliveries"][0]["settings"] = settings.clone();
    browser.push(request).await;
    browser.wait(&post, &mastodon, "published").await;
    setup.asked(&post).await;
    assert_eq!(setup.texts(), ["Fresh bread"]);
    // The next post starts with the same settings, as everywhere.
    assert_eq!(browser.data_of(manual).await["defaults"], settings);
    // An older browser has no link, and does not say when.
    let error = browser.resolve(&post, manual, true).await;
    assert_eq!(error, Value::Null);
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["url"], Value::Null);
}

#[tokio::test]
async fn it_is_never_too_late_to_publish_by_hand() {
    let setup = Setup::manual().await;
    let post = setup.publish_by_hand("Fresh bread", later()).await;
    let stopped = setup.crash().await;
    stopped.pass_time(-3 * 86_400).await;
    let setup = stopped.start();
    setup.asked(&post).await;
    // Another start asks nothing else.
    let setup = setup.crash().await.start();
    setup.asked(&post).await;

    // A device that was offline for a day sends a request, and does not know whether it has arrived.
    let text = "Fresh cake";
    let post = setup.browser().draft(text, &[&setup.channel]).await;
    let mut request = publish_by_hand(&post, text, None, &[&setup.channel]);
    request["requested_at"] = ((unix_now() - 86_400) * 1000).into();
    request["resent"] = true.into();
    setup.browser().push(request).await;
    setup.asked(&post).await;
}

#[tokio::test]
async fn slow_networks_do_not_hold_up_what_is_published_by_hand() {
    let setup = Setup::manual().await;
    let browser = setup.browser();
    let mastodon = browser.connect_mastodon(&setup.fake, KEY).await;
    let mut slow = Vec::new();
    for text in ["One", "Two", "Three", "Four"] {
        let (go_on, ready) = oneshot::channel();
        setup
            .fake
            .next("POST /api/v1/statuses", Reaction::Wait(ready));
        let post = browser.draft(text, &[&mastodon]).await;
        browser.push(publish(&post, text, None, &[&mastodon])).await;
        browser.wait(&post, &mastodon, "submitting").await;
        slow.push((post, go_on));
    }
    let post = setup.publish_by_hand("Fresh bread", None).await;
    setup.asked(&post).await;
    for (post, go_on) in slow {
        go_on.send(None).unwrap();
        browser.wait(&post, &mastodon, "published").await;
    }
}

#[tokio::test]
async fn an_answer_without_a_connection_counts_from_when_it_was_given() {
    // The time came while Piggy was off, so it does not know it yet.
    let setup = Setup::manual().await;
    let post = setup.publish_by_hand("Fresh bread", later()).await;
    let stopped = setup.crash().await;
    stopped.pass_time(-7200).await;
    let browser = Browser::sign_in(&stopped.server).await;
    let channel = &stopped.channel;
    let error = browser.say_posted(&post, channel, Value::Null, 3600).await;
    assert_eq!(error, Value::Null);
    let delivery = browser.delivery(&post, channel).await.unwrap();
    assert_eq!(delivery["state"], "published");
    let hours = (unix_now() - delivery["published_at"].as_i64().unwrap()) as f64 / 3600.0;
    assert!((0.99..1.01).contains(&hours), "{hours}");
    let setup = stopped.start();
    setup.publish_by_hand("Fresh cake", None).await;
    assert_eq!(setup.wait(&post, "published").await, delivery);
}

#[tokio::test]
async fn the_link_to_a_post_is_a_web_address() {
    let setup = Setup::manual().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    let post = setup.publish_by_hand("Fresh bread", None).await;
    setup.asked(&post).await;
    for link in ["", "bakery", "javascript:alert(1)", "data:text/html,Hi"] {
        let error = browser.say_posted(&post, channel, link.into(), 0).await;
        let refusal = "The link to the post is not a web address. Nothing was changed.";
        assert_eq!(error, refusal, "{link}");
        setup.asked(&post).await;
    }
}

#[tokio::test]
async fn the_user_can_decide_against_a_post() {
    let setup = Setup::manual().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    for at in [later(), None] {
        let post = setup.publish_by_hand("Fresh bread", at).await;
        if at.is_none() {
            setup.asked(&post).await;
        }
        assert_eq!(browser.unschedule(&post, channel).await, Value::Null);
        // At once, because nobody else has it.
        let delivery = browser.delivery(&post, channel).await.unwrap();
        assert_eq!(delivery["state"], "canceled");
        // They can still change their mind.
        setup.publish_again(&post, "Fresh bread", None).await;
        setup.asked(&post).await;
    }
}

#[tokio::test]
async fn a_post_gets_another_time() {
    let setup = Setup::manual().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    let post = setup.publish_by_hand("Fresh bread", later()).await;
    let tomorrow = unix_now() + 86_400;
    let new_time = browser.new_time(&post, &[channel], tomorrow).await;
    assert_eq!(browser.push(new_time).await.0, Value::Null);
    let moved = |delivery: &Value| delivery["due_at"] == tomorrow;
    let delivery = browser.wait_until(&post, channel, moved).await;
    assert_eq!(delivery["state"], "pending");
    setup.make_due().await;
    setup.asked(&post).await;
}

/// A phone without a connection moves the post, and the user publishes it at the new time. Meanwhile it was due at the old
/// one.
#[tokio::test]
async fn a_post_that_was_moved_and_published_without_a_connection() {
    let setup = Setup::manual().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    let post = setup.publish_by_hand("Fresh bread", later()).await;
    let first = setup.wait(&post, "pending").await["request"].take();
    let new_time = browser.new_time(&post, &[channel], unix_now() + 3600).await;
    setup.make_due().await;
    setup.asked(&post).await;
    let answer = posted(&post, channel, &[&new_time["id"], &first]);
    let refusal = "It is time to post this on LinkedIn already, so its time was not changed.";
    assert_eq!(browser.push(new_time).await.0, refusal);
    setup.asked(&post).await;
    assert_eq!(browser.push(answer).await.0, Value::Null);
    assert_eq!(setup.wait(&post, "published").await["url"], PAGE);
}

/// The user has published it, so nothing that happened elsewhere changes that.
#[tokio::test]
async fn what_the_user_has_posted_counts() {
    let setup = Setup::manual().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    // Another device changes the text before the request arrives.
    let changed = browser.draft("Fresh cake", &[channel]).await;
    let request = publish_by_hand(&changed, "Fresh bread", None, &[channel]);
    browser.push(request.clone()).await;
    setup.error(&changed, "failed").await;
    let mut answers = vec![(changed.clone(), request["id"].clone())];
    // Or it takes the post back, or gives it another time.
    for is_moved in [false, true] {
        let post = setup.publish_by_hand("Fresh rolls", later()).await;
        let known = setup.wait(&post, "pending").await["request"].take();
        if is_moved {
            let new_time = browser.new_time(&post, &[channel], unix_now() + 3600).await;
            assert_eq!(browser.push(new_time).await.0, Value::Null);
        } else {
            browser.unschedule(&post, channel).await;
            setup.wait(&post, "canceled").await;
        }
        answers.push((post, known));
    }
    for (post, known) in &answers {
        let answer = posted(post, channel, &[known]);
        assert_eq!(browser.push(answer).await.0, Value::Null);
        let delivery = setup.wait(post, "published").await;
        assert_eq!(delivery["url"], PAGE);
        assert_eq!(delivery["error"], Value::Null);
    }
    let delivery = setup.wait(&changed, "published").await;
    assert_eq!(delivery["content"]["segments"][0]["text"], "Fresh bread");
    // It cannot be published twice.
    let refusal = "The post is already published on LinkedIn, so it was not published there again.";
    let again = publish_by_hand(&changed, "Fresh cake", None, &[channel]);
    assert_eq!(browser.push(again).await.0, refusal);
}

#[tokio::test]
async fn an_answer_is_only_about_what_the_user_saw() {
    let setup = Setup::manual().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    // Another device publishes another text.
    let post = setup.publish_by_hand("Fresh bread", None).await;
    let known = setup.asked(&post).await["request"].take();
    browser.unschedule(&post, channel).await;
    let [before, after] = ["Fresh bread", "Fresh cake"].map(|text| segment(&post, text));
    browser.push(save(&post, &[before], &[after])).await;
    setup.publish_again(&post, "Fresh cake", None).await;
    setup.asked(&post).await;
    let error = browser.push(posted(&post, channel, &[&known])).await.0;
    let refusal =
        "This post was published again or got another time on another device in the meantime.";
    assert!(error.as_str().unwrap().starts_with(refusal), "{error}");
    setup.asked(&post).await;

    // Or takes the channel out of the draft, so that Piggy never had it there.
    let post = browser.draft("Fresh rolls", &[]).await;
    let request = publish_by_hand(&post, "Fresh rolls", None, &[channel]);
    browser.push(request.clone()).await;
    let error = browser
        .push(posted(&post, channel, &[&request["id"]]))
        .await
        .0;
    let refusal = "Piggy could not save that you have posted this on LinkedIn (Bakery).";
    assert!(error.as_str().unwrap().starts_with(refusal), "{error}");
}

#[tokio::test]
async fn a_manual_channel_is_added_and_removed() {
    let setup = Setup::manual().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    let data = browser.data_of(channel).await;
    let expected = [
        ("service", json!("direct")),
        ("platform", json!("linkedin")),
        ("name", json!("Bakery")),
        ("state", json!("ready")),
        ("reminders", json!("always")),
    ];
    for (field, value) in expected {
        assert_eq!(data[field], value, "{field}");
    }
    let other = browser.add_manual("linkedin", "Ada").await;
    let x = browser.add_manual("x", "Bakery").await;
    assert!(other != *channel && x != *channel);

    let post = setup.publish_by_hand("Fresh bread", later()).await;
    assert_eq!(browser.remove_manual(channel).await, StatusCode::NO_CONTENT);
    assert_eq!(browser.data_of(channel).await["state"], "gone");
    assert_eq!(browser.data_of(&other).await["state"], "ready");
    // Also if Piggy is off at that time.
    let stopped = setup.crash().await;
    stopped.pass_time(-7200).await;
    let setup = stopped.start();
    let (browser, channel) = (setup.browser(), &setup.channel);
    let error = setup.error(&post, "failed").await;
    assert_eq!(error, "This channel is not connected any more.");
    // The same name is the same channel, so what was chosen for it comes back.
    let again = browser.add_manual("linkedin", " bakery ").await;
    assert_eq!(again, *channel);
    let data = browser.data_of(channel).await;
    assert_eq!(
        (&data["state"], &data["name"]),
        (&json!("ready"), &json!("bakery"))
    );
    setup.publish_again(&post, "Fresh bread", None).await;
    setup.asked(&post).await;
}

#[tokio::test]
async fn only_manual_channels_are_added_and_removed_this_way() {
    let setup = Setup::manual().await;
    let browser = setup.browser();
    let long = "a".repeat(101);
    for (network, name, error) in [
        // Piggy publishes there by itself.
        ("mastodon", "Bakery", "Piggy does not know this network."),
        ("tiktok", "Bakery", "Piggy does not know this network."),
        ("x", " ", "Enter a name."),
        ("x", &long, "This name is too long."),
    ] {
        let mut response = browser.try_manual(network, name).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(json_body(&mut response).await["error"], error);
    }
    let mastodon = browser.connect_mastodon(&setup.fake, KEY).await;
    for channel in [&mastodon, &id()] {
        assert_eq!(browser.remove_manual(channel).await, StatusCode::NOT_FOUND);
    }
    assert_eq!(browser.data_of(&mastodon).await["state"], "ready");
    // It needs a login, like everything else.
    let visitor = setup.server.browser("");
    let response = visitor.try_manual("x", "Bakery").await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        visitor.remove_manual(&setup.channel).await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn a_restored_backup_does_not_ask_again() {
    let setup = Setup::manual().await;
    let channel = setup.channel.clone();
    let waiting = setup.publish_by_hand("Fresh bread", later()).await;
    let lost = setup.browser().draft("Fresh cake", &[&channel]).await;
    let forgotten = setup.publish_by_hand("Fresh rolls", later()).await;
    let backup = setup.server.back_up().await;
    setup.make_due().await;
    for post in [&waiting, &forgotten] {
        setup.asked(post).await;
        setup
            .browser()
            .say_posted(post, &channel, PAGE.into(), 0)
            .await;
    }
    let (row, known) = setup.known(&waiting).await;

    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    browser.restore(&row, known, 0).await;
    let delivery = setup.wait(&waiting, "published").await;
    assert_eq!(delivery["url"], PAGE);
    // A request without an answer: nobody can have published it but the user.
    let request = publish_by_hand(&lost, "Fresh cake", None, &[&channel]);
    browser.restore(&id(), sent(&request, 0), 0).await;
    setup.asked(&lost).await;
    // Or not yet, if its time has not come.
    let tomorrow = Some(unix_now() + 86_400);
    let early = browser.draft("Fresh scones", &[&channel]).await;
    let request = publish_by_hand(&early, "Fresh scones", tomorrow, &[&channel]);
    browser.restore(&id(), sent(&request, 0), 0).await;
    let delivery = setup.wait(&early, "pending").await;
    assert_eq!(delivery["check_at"], json!(tomorrow));
    assert_eq!(delivery["error"], Value::Null);
    // What no browser knows is asked again.
    setup.make_due().await;
    setup.asked(&forgotten).await;
    assert_eq!(setup.fake.take(), [""; 0]);
}

#[tokio::test]
async fn a_restored_backup_does_not_ask_for_what_the_user_has_decided_against() {
    let setup = Setup::manual().await;
    let channel = setup.channel.clone();
    let due = setup.publish_by_hand("Fresh bread", None).await;
    let other = setup.publish_by_hand("Fresh cake", None).await;
    let early = setup.publish_by_hand("Fresh rolls", later()).await;
    setup.asked(&due).await;
    setup.asked(&other).await;
    let backup = setup.server.back_up().await;
    let mut known = Vec::new();
    for post in [&due, &other, &early] {
        setup.browser().unschedule(post, &channel).await;
        if *post == other {
            // They tried once more after that.
            setup.publish_again(post, "Fresh cake", None).await;
            setup.asked(post).await;
            setup.browser().unschedule(post, &channel).await;
        }
        known.push(setup.known(post).await);
    }

    let setup = setup.crash().await.restore(backup);
    setup.make_due().await;
    setup.asked(&early).await;
    for (row, known) in &known {
        setup.browser().restore(row, known.clone(), 0).await;
    }
    for post in [&due, &other, &early] {
        let delivery = setup.wait(post, "canceled").await;
        // Otherwise no agent could change the draft.
        assert_eq!(delivery["doubt"], Value::Null);
    }
    // Another browser only sees by this number that a backup was restored, so the same again must not change it.
    let (_, seq) = setup.browser().pull(0, false).await;
    for (row, known) in &known {
        setup.browser().restore(row, known.clone(), 0).await;
    }
    assert_eq!(setup.browser().pull(0, false).await.1, seq);
}

#[tokio::test]
async fn a_restored_backup_can_lack_the_channel() {
    let setup = Setup::manual().await;
    let backup = setup.server.back_up().await;
    let x = setup.browser().add_manual("x", "Bakery").await;
    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    let [due, early, unwanted] = [None, later(), later()].map(|at| {
        let post = id();
        let request = publish_by_hand(&post, "Fresh bread", at, &[&x]);
        (post, request)
    });
    for (_, request) in [&due, &early, &unwanted] {
        browser.restore(&id(), sent(request, 0), 0).await;
    }
    // Nobody knows yet that the user publishes there by hand.
    browser.unschedule(&unwanted.0, &x).await;
    assert_eq!(browser.add_manual("x", "Bakery").await, x);
    for ((post, request), state) in [(due, "unknown"), (early, "pending"), (unwanted, "canceled")] {
        let is_it = |delivery: &Value| delivery["state"] == state && delivery["error"].is_null();
        let delivery = browser.wait_until(&post, &x, is_it).await;
        let at = if state == "pending" {
            &request["at"]
        } else {
            &Value::Null
        };
        assert_eq!(&delivery["check_at"], at, "{state}");
        assert_eq!(delivery["canceling"], false, "{state}");
    }
}

#[tokio::test]
async fn a_restored_backup_without_the_channel_hides_nothing_that_the_user_has_said() {
    let setup = Setup::manual().await;
    let backup = setup.server.back_up().await;
    let x = setup.browser().add_manual("x", "Bakery").await;
    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    let mut known = Vec::new();
    for (state, url) in [("published", PAGE.into()), ("canceled", Value::Null)] {
        for at in [None, later()] {
            let (row, post) = (id(), id());
            let mut delivery = sent(&publish_by_hand(&post, "Fresh bread", at, &[&x]), 0);
            delivery["reminder"] = true.into();
            if at.is_some() {
                delivery["state"] = "pending".into();
                delivery["check_at"] = at.into();
            }
            // This device was offline when the user said on another one what became of the post.
            browser.restore(&row, delivery.clone(), 0).await;
            delivery["state"] = state.into();
            delivery["check_at"] = Value::Null;
            delivery["url"] = url.clone();
            browser.restore(&row, delivery, 0).await;
            known.push((post, state, url.clone()));
        }
    }
    // While the channel is gone, the page asks like for every other account.
    let post = browser.draft("Fresh cake", &[]).await;
    let request = publish_by_hand(&post, "Fresh cake", None, &[&x]);
    browser.restore(&id(), sent(&request, 0), 0).await;
    assert_eq!(browser.resolve(&post, &x, false).await, Value::Null);
    browser.wait(&post, &x, "failed").await;

    browser.add_manual("x", "Bakery").await;
    let choice = json!({ "type": "save_channels", "post": post, "add": [x], "remove": [] });
    browser.push(with_id(choice)).await;
    let at = later();
    let request = publish_by_hand(&post, "Fresh cake", at, &[&x]);
    assert_eq!(browser.push(request).await.0, Value::Null);
    let now = setup.publish_by_hand("Fresh rolls", None).await;
    setup.asked(&now).await;
    let delivery = browser.delivery(&post, &x).await.unwrap();
    assert_eq!(delivery["state"], "pending");
    assert_eq!(delivery["check_at"], json!(at));
    for (post, state, url) in known {
        let delivery = browser.delivery(&post, &x).await.unwrap();
        assert_eq!(
            (&delivery["state"], &delivery["url"]),
            (&state.into(), &url)
        );
    }
}
