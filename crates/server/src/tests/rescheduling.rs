//! Posts that Piggy keeps until their time, and that get another one.

use std::slice::from_ref;

use tokio::sync::oneshot;

use super::{
    backups::sent,
    bots::MAY_BE_THERE,
    direct::{OLD_ID, SAME_SECOND, Setup},
    fake::{Fake, Reaction},
    mastodon::OTHER_KEY,
    media::upload_png,
    publishing::{connect, later, publish},
    sync::{id, save, segment, with_id},
    telegram::NEWS,
    *,
};
use crate::{delivery::MAY_BE_OUT, time::unix_now};

const POST: &str = "POST /api/v1/statuses";
/// A look for a post begins with this.
const APP: &str = "GET /api/v1/apps/verify_credentials";
const MISSED: &str =
    "The time that you chose has passed, and Piggy could not publish the post in time.";
const TOO_LATE: &str = "You wanted to publish this a while ago, but Piggy could not do it then. Publish it again if you still want to.";
const REPLACED: &str = "This post was published again or got another time on another device in the meantime. Look at it again before you change it.";
const HAD_ARRIVED: &str =
    "The post had arrived at Mastodon the first time, so it was not sent again.";
const NOT_SCHEDULED: &str = "This post is not scheduled any more, so its time was not changed.";

impl Setup {
    /// Asks for another time, and returns the error.
    pub async fn reschedule(&self, post: &str, at: i64) -> Value {
        let browser = self.browser();
        let request = browser.new_time(post, &[&self.channel], at).await;
        browser.push(request).await.0
    }

    async fn delivery(&self, post: &str) -> Value {
        let delivery = self.browser().delivery(post, &self.channel).await;
        delivery.unwrap()
    }
}

/// What the user sees of the two is the time.
fn is_same_but_for_the_time(before: &Value, after: &Value) -> bool {
    let fields = [
        "state", "key", "content", "draft", "doubt", "error", "reminder",
    ];
    fields.iter().all(|field| before[field] == after[field])
}

#[tokio::test]
async fn a_post_goes_out_once_and_at_the_new_time() {
    let setup = Setup::new().await;
    let now = unix_now();
    let postponed = setup.publish("Fresh bread", Some(now + 2)).await;
    let brought_forward = setup.publish("Fresh cake", later()).await;
    let before = setup.delivery(&postponed).await;
    assert_eq!(setup.reschedule(&postponed, now + 4).await, Value::Null);
    assert_eq!(
        setup.reschedule(&brought_forward, now + 1).await,
        Value::Null
    );
    let after = setup.delivery(&postponed).await;
    assert!(is_same_but_for_the_time(&before, &after));
    assert_ne!(after["request"], before["request"]);
    assert_eq!(
        (&after["due_at"], &after["check_at"]),
        (&json!(now + 4), &json!(now + 4))
    );

    setup.wait(&brought_forward, "published").await;
    while unix_now() < now + 3 {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(setup.texts(), ["Fresh cake"]);
    let delivery = setup.wait(&postponed, "published").await;
    assert!(delivery["published_at"].as_i64().unwrap() >= now + 4);
    assert_eq!(setup.texts(), ["Fresh cake", "Fresh bread"]);
}

/// A new `publish` would be refused, because the user sees something else by now.
#[tokio::test]
async fn the_content_stays_what_it_was() {
    let setup = Setup::new().await;
    let post = setup.publish("Fresh bread", later()).await;
    let (old, new) = (segment(&post, "Fresh bread"), segment(&post, "Stale bread"));
    setup.browser().push(save(&post, &[old], &[new])).await;
    assert_eq!(setup.reschedule(&post, unix_now()).await, Value::Null);
    setup.wait(&post, "published").await;
    assert_eq!(setup.texts(), ["Fresh bread"]);
}

/// Of two devices, the second one has not seen the new time.
#[tokio::test]
async fn a_time_from_another_device_is_not_replaced_unseen() {
    let setup = Setup::new().await;
    let (browser, channels) = (setup.browser(), [&*setup.channel]);
    let post = setup.publish("Fresh bread", later()).await;
    let at = unix_now() + 7200;
    let first = browser.new_time(&post, &channels, at).await;
    let second = browser.new_time(&post, &channels, at + 60).await;
    let seen = json!({ "channel": channels[0], "request": first["deliveries"][0]["request"] });
    let unschedule = json!({ "type": "unschedule", "post": post, "deliveries": [seen] });
    assert_eq!(browser.push(first.clone()).await.0, Value::Null);
    let moved = setup.delivery(&post).await;
    assert_eq!(moved["due_at"], at);
    for late in [second.clone(), with_id(unschedule), second] {
        assert_eq!(browser.push(late).await.0, REPLACED);
        assert_eq!(setup.delivery(&post).await, moved);
    }

    // The answer got lost, and the time was changed again since.
    assert_eq!(setup.reschedule(&post, at + 120).await, Value::Null);
    let moved = setup.delivery(&post).await;
    assert_eq!(browser.push(first).await.0, Value::Null);
    assert_eq!(setup.delivery(&post).await, moved);
}

#[tokio::test]
async fn what_is_not_waiting_keeps_its_time() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let at = unix_now() + 7200;
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(POST, Reaction::Wait(ready));
    let post = setup.publish("Fresh bread", later()).await;
    setup.make_due().await;
    setup.fake.until(POST).await;
    assert_eq!(
        setup.reschedule(&post, at).await,
        "The post is going out on Mastodon already, so its time cannot be changed any more."
    );
    go_on.send(None).unwrap();
    let published = setup.wait(&post, "published").await;
    assert_eq!(
        setup.reschedule(&post, at).await,
        "The post is already published on Mastodon, so its time was not changed."
    );
    assert_eq!(setup.delivery(&post).await, published);

    let post = setup.publish("Fresh cake", later()).await;
    browser.unschedule(&post, &setup.channel).await;
    assert_eq!(setup.reschedule(&post, at).await, NOT_SCHEDULED);
    assert_eq!(setup.delivery(&post).await["state"], "canceled");

    let post = setup.publish("Fresh rolls", later()).await;
    setup
        .server
        .sql("UPDATE delivery SET state = 'unknown' WHERE state = 'pending' RETURNING 1")
        .await;
    assert_eq!(
        setup.reschedule(&post, at).await,
        "The post may be on Mastodon already, so its time was not changed."
    );
    assert_eq!(setup.texts(), ["Fresh bread"]);
}

#[tokio::test]
async fn a_post_that_a_service_has_keeps_its_time() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    browser
        .push(publish(&post, "Fresh bread", later(), &[&x]))
        .await;
    let scheduled = browser.wait(&post, &x, "scheduled").await;
    for at in [Some(unix_now() + 7200), None] {
        let mut request = browser.new_time(&post, &[&x], 0).await;
        request["at"] = json!(at);
        assert_eq!(
            browser.push(request).await.0,
            "Buffer has this post, so you have to unschedule it to change its time."
        );
        assert_eq!(browser.delivery(&post, &x).await.unwrap(), scheduled);
    }
}

#[tokio::test]
async fn all_channels_get_the_new_time_or_none() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let cafe = browser.connect_mastodon(&setup.fake, OTHER_KEY).await;
    let channels = [&*setup.channel, &*cafe];
    let post = browser.draft("Fresh bread", &channels).await;
    let due = later();
    browser
        .push(publish(&post, "Fresh bread", due, &channels))
        .await;
    let at = unix_now() + 7200;
    let times = async || {
        let mut times = Vec::new();
        for channel in channels {
            let delivery = browser.delivery(&post, channel).await.unwrap();
            times.push(delivery["due_at"].as_i64());
        }
        times
    };
    let request = browser.new_time(&post, &channels, at).await;
    assert_eq!(browser.push(request).await.0, Value::Null);
    assert_eq!(times().await, [Some(at); 2]);

    // This device does not know yet that another one has published it there too.
    let request = browser.new_time(&post, &channels[..1], at + 60).await;
    assert_eq!(browser.push(request).await.0, REPLACED);
    assert_eq!(times().await, [Some(at); 2]);

    browser.unschedule(&post, &cafe).await;
    let request = browser.new_time(&post, &channels, at + 60).await;
    assert_eq!(browser.push(request).await.0, NOT_SCHEDULED);
    assert_eq!(times().await, [Some(at); 2]);
    assert_eq!(setup.reschedule(&post, at + 60).await, Value::Null);
    assert_eq!(times().await, [Some(at + 60), Some(at)]);
}

/// The old time has come, and Piggy gets the post ready.
#[tokio::test]
async fn a_new_time_stops_an_upload_for_the_old_one() {
    let setup = Setup::new().await;
    let (browser, image) = (setup.browser(), id());
    upload_png(&browser, &image).await;
    let (post, mut request) = browser.draft_with(&image, "", &[&setup.channel]).await;
    request["at"] = unix_now().into();
    let (go_on, ready) = oneshot::channel();
    setup.fake.next("POST /api/v2/media", Reaction::Wait(ready));
    browser.push(request).await;
    setup.fake.until("POST /api/v2/media").await;
    assert_eq!(
        setup.reschedule(&post, unix_now() + 3600).await,
        Value::Null
    );
    go_on.send(None).unwrap();
    let other = setup.publish("Other", None).await;
    setup.wait(&other, "published").await;
    assert_eq!(setup.delivery(&post).await["state"], "pending");
    assert_eq!(setup.texts(), ["Other"]);

    setup.make_due().await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.texts(), ["Other", "Look"]);
}

/// An offline device can send a new time when that has passed. It is the same as for a `publish`.
#[tokio::test]
async fn a_new_time_that_has_passed_is_not_used_without_a_question() {
    let setup = Setup::new().await;
    let post = setup.publish("Fresh bread", later()).await;
    assert_eq!(setup.reschedule(&post, unix_now() - 60).await, Value::Null);
    setup.wait(&post, "published").await;

    // Nobody saw that before choosing a later one, but the user has to schedule the post again all the same.
    let post = setup.publish("Old bread", later()).await;
    let (browser, channel) = (setup.browser(), &*setup.channel);
    let missed = browser.new_time(&post, &[channel], unix_now() - 3600).await;
    let mut last = browser.new_time(&post, &[channel], unix_now() + 7200).await;
    last["deliveries"][0]["request"] = missed["id"].clone();
    let answer = browser.push_all(&[missed, last]).await;
    assert_eq!(answer["results"][0]["error"], Value::Null);
    assert_eq!(answer["results"][1]["error"], NOT_SCHEDULED);
    assert_eq!(setup.error(&post, "failed").await, MISSED);
    // The old time does not count any more either.
    let sql = "SELECT count(*) FROM delivery WHERE state = 'failed' AND check_at IS NOT NULL";
    assert_eq!(setup.server.sql(sql).await, 0);
    assert_eq!(setup.texts(), ["Fresh bread"]);
}

/// The clock of the device is 20 minutes behind, or an hour ahead.
const WRONG_CLOCKS: [i64; 2] = [-20 * 60, 60 * 60];

/// Sends a request that the user made some seconds ago, and returns the error.
async fn push_by(browser: &Browser<'_>, clock: i64, mut request: Value, seconds: i64) -> Value {
    let now = unix_now() + clock;
    request["requested_at"] = ((now - seconds) * 1000).into();
    let body = json!({ "mutations": [request], "now": now * 1000 }).to_string();
    let mut response = browser.send(Method::POST, "/api/sync/push", body).await;
    json_body(&mut response).await["results"][0]["error"].take()
}

impl Setup {
    /// What publishes two posts `at` a time or now: one that was scheduled for later, and a draft.
    async fn requests(&self, at: Option<i64>) -> [(String, Value); 2] {
        let (browser, channels) = (self.browser(), [&*self.channel]);
        let scheduled = self.publish("Fresh bread", later()).await;
        let mut request = browser.new_time(&scheduled, &channels, 0).await;
        request["at"] = json!(at);
        let draft = browser.draft("Fresh cake", &channels).await;
        let other = publish(&draft, "Fresh cake", at, &channels);
        [(scheduled, request), (draft, other)]
    }
}

#[tokio::test]
async fn a_scheduled_post_goes_out_now_whatever_the_clock_of_the_device_says() {
    for clock in WRONG_CLOCKS {
        let setup = Setup::new().await;
        // A device can have been offline since.
        for (minutes, state, error) in [
            (0, "published", Value::Null),
            (14, "published", Value::Null),
            (16, "failed", json!(TOO_LATE)),
        ] {
            for (post, request) in setup.requests(None).await {
                let refused = push_by(&setup.browser(), clock, request, minutes * 60).await;
                assert_eq!(refused, Value::Null);
                let delivery = setup.wait(&post, state).await;
                assert_eq!(
                    (&delivery["error"], &delivery["due_at"]),
                    (&error, &Value::Null)
                );
            }
        }
    }
}

/// The time came between the press and the request. It is still the one that the user chose.
#[tokio::test]
async fn a_time_that_passes_right_then_is_not_now() {
    let [behind, ahead] = WRONG_CLOCKS;
    let setup = Setup::new().await;
    for (clock, state, error) in [
        (ahead, "pending", Value::Null),
        (behind, "failed", json!(MISSED)),
    ] {
        let at = unix_now() + clock - 1;
        for (post, request) in setup.requests(Some(at)).await {
            push_by(&setup.browser(), clock, request, 0).await;
            let delivery = setup.wait(&post, state).await;
            assert_eq!(
                (&delivery["error"], &delivery["due_at"]),
                (&error, &json!(at))
            );
        }
    }
    assert_eq!(setup.texts(), [""; 0]);
}

/// The server had published the post, and then lost that with a backup. The answer never arrived, or a browser knows that
/// the post was going out.
#[tokio::test]
async fn a_post_that_went_out_now_is_not_published_twice() {
    let [behind, ahead] = WRONG_CLOCKS;
    for (clock, is_known) in [(behind, false), (ahead, false), (0, true)] {
        let setup = Setup::new().await;
        let [(post, mut request), _] = setup.requests(None).await;
        let backup = setup.server.back_up().await;
        let (go_on, ready) = oneshot::channel();
        setup.fake.next(POST, Reaction::Wait(ready));
        push_by(&setup.browser(), clock, request.clone(), 0).await;
        setup.fake.until(POST).await;
        let (row, known) = setup.known(&post).await;
        go_on.send(None).unwrap();
        setup.wait(&post, "published").await;

        let setup = setup.crash().await.restore(backup);
        setup.wait(&post, "pending").await;
        setup.fake.take();
        if is_known {
            setup.browser().restore(&row, known, clock).await;
        } else {
            request["resent"] = true.into();
            push_by(&setup.browser(), clock, request, 0).await;
        }
        let delivery = setup.wait(&post, "published").await;
        assert_eq!(delivery["remote_id"], "toot-1", "{clock} {is_known}");
        assert_eq!(setup.fake.count(POST), 0, "{clock} {is_known}");
    }
}

/// A device that got no answer to a new time does not know whether the server took it. Both can be refused, so what comes
/// next names what the server had before too.
#[tokio::test]
async fn a_device_without_an_answer_can_name_what_was_there_before() {
    let setup = Setup::new().await;
    let (browser, channel) = (setup.browser(), &*setup.channel);
    for other in [None, Some(json!({ "channel": id(), "request": id() }))] {
        let is_refused = other.is_some();
        let post = setup.publish("Fresh bread", later()).await;
        let before = setup.delivery(&post).await["request"].take();
        let mut first = browser.new_time(&post, &[channel], unix_now() + 7200).await;
        let seen = first["deliveries"].as_array_mut().unwrap();
        seen.extend(other);
        let named = json!({ "channel": channel, "request": first["id"], "earlier": [before] });
        let mut second = browser.new_time(&post, &[channel], unix_now() + 9000).await;
        second["deliveries"] = json!([named]);
        let named = json!({
            "channel": channel, "request": second["id"], "earlier": [first["id"], before],
        });
        let unschedule =
            with_id(json!({ "type": "unschedule", "post": post, "deliveries": [named] }));

        assert_eq!(browser.push(first).await.0 != Value::Null, is_refused);
        assert_eq!(browser.push(second.clone()).await.0, Value::Null);
        assert_eq!(setup.delivery(&post).await["due_at"], second["at"]);
        assert_eq!(browser.push(unschedule.clone()).await.0, Value::Null);
        assert_eq!(setup.delivery(&post).await["state"], "canceled");

        // What nobody named is not taken back.
        browser
            .push(publish(&post, "Fresh bread", later(), &[channel]))
            .await;
        let now = setup.delivery(&post).await["request"].take();
        let mut unschedule = with_id(unschedule);
        assert_eq!(browser.push(unschedule.clone()).await.0, REPLACED);
        unschedule["deliveries"][0]["earlier"] = json!([now]);
        assert_eq!(browser.push(with_id(unschedule)).await.0, Value::Null);
        assert_eq!(setup.delivery(&post).await["state"], "canceled");
    }
}

/// Piggy looks for an earlier attempt while the time changes.
#[tokio::test]
async fn a_new_time_does_not_hide_an_earlier_attempt() {
    let setup = Setup::new().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    setup.fake.next(POST, Reaction::Lost);
    setup.fake.next(APP, Reaction::Silent);
    let post = setup.publish("Fresh bread", None).await;
    setup.fake.until(APP).await;
    let sql = "UPDATE delivery SET state = 'failed', check_at = NULL,
        doubt = json_object('content', json(content), 'reminder', json('false'),
            'submitted_at', submitted_at) RETURNING 1";
    setup.server.sql(sql).await;
    setup.fake.take();
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(APP, Reaction::Wait(ready));
    browser
        .push(publish(&post, "Fresh bread", later(), &[channel]))
        .await;
    setup.fake.until(APP).await;
    assert_eq!(
        setup.reschedule(&post, unix_now() + 7200).await,
        Value::Null
    );
    go_on.send(None).unwrap();
    setup.wait(&post, "published").await;
    assert_eq!(setup.texts(), ["Fresh bread"]);
}

/// Piggy has looked for an earlier attempt already, and does that once more when the post is due. Until then, a new time
/// needs nothing from the network, which could refuse the login.
#[tokio::test]
async fn a_new_time_does_not_look_again() {
    let setup = Setup::new().await;
    let (browser, channel) = (setup.browser(), &*setup.channel);
    setup.fake.next(POST, Reaction::Answer(503, &[], json!({})));
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "failed").await;
    browser
        .push(publish(&post, "Fresh bread", later(), &[channel]))
        .await;
    let waits = |delivery: &Value| delivery["doubt"]["was_looked_for"] == true;
    browser.wait_until(&post, channel, waits).await;
    let (_go_on, ready) = oneshot::channel();
    setup.fake.next(APP, Reaction::Wait(ready));
    let at = unix_now() + 7200;
    assert_eq!(setup.reschedule(&post, at).await, Value::Null);
    let delivery = setup.delivery(&post).await;
    assert_eq!(
        (&delivery["check_at"], &delivery["doubt"]["was_looked_for"]),
        (&json!(at), &json!(true))
    );
}

/// Only a browser knows the new time. Another one still has the old one. Both were chosen in the same second, and the
/// clock of the device with the new one is behind.
#[tokio::test]
async fn a_backup_does_not_bring_the_old_time_back() {
    for older_first in [true, false] {
        let setup = Setup::new().await;
        let browser = setup.browser();
        let post = setup.publish("Fresh bread", later()).await;
        setup.server.sql(SAME_SECOND).await;
        let backup = setup.server.back_up().await;
        let older = browser.rows("delivery").await.remove(0);
        let at = unix_now() + 7200;
        let mut request = browser.new_time(&post, &[&setup.channel], at).await;
        request["id"] = OLD_ID.into();
        assert_eq!(browser.push(request).await.0, Value::Null);
        let newer = browser.rows("delivery").await.remove(0);
        drop(browser);

        let setup = setup.crash().await.restore(backup);
        let browser = setup.browser();
        let mut known = [older, newer.clone()];
        if !older_first {
            known.reverse();
        }
        for (id, delivery) in known {
            browser.restore(&id, delivery, 0).await;
        }
        let delivery = setup.wait(&post, "pending").await;
        for field in ["request", "key", "due_at", "check_at", "doubt"] {
            assert_eq!(delivery[field], newer.1[field], "{field}");
        }
        setup.make_due().await;
        setup.wait(&post, "published").await;
        assert_eq!(setup.texts(), ["Fresh bread"]);
    }
}

/// The server had published the post at the new time, and then lost that. The answer never arrived, so the browser asks
/// again.
#[tokio::test]
async fn a_new_time_that_a_backup_does_not_have_publishes_nothing_twice() {
    for late in [60, 3600] {
        let setup = Setup::new().await;
        let browser = setup.browser();
        let post = setup.publish("Fresh bread", later()).await;
        let backup = setup.server.back_up().await;
        let now = unix_now();
        let mut request = browser.new_time(&post, &[&setup.channel], now).await;
        browser.push(request.clone()).await;
        setup.wait(&post, "published").await;
        drop(browser);

        let setup = setup.crash().await.restore(backup);
        setup.wait(&post, "pending").await;
        setup.fake.take();
        request["at"] = (now - late).into();
        request["resent"] = true.into();
        setup.browser().push(request).await;
        let delivery = setup.wait(&post, "published").await;
        assert_eq!(delivery["remote_id"], "toot-1");
        assert_eq!(setup.fake.count(POST), 0);
    }
}

/// As above, but the backup does not have one of the accounts either, so the new time is refused.
#[tokio::test]
async fn a_refused_time_does_not_hide_that_the_post_went_out() {
    let setup = Setup::new().await;
    let browser = setup.browser();
    let post = setup.publish("Fresh bread", later()).await;
    let backup = setup.server.back_up().await;
    let mut request = browser.new_time(&post, &[&setup.channel], unix_now()).await;
    browser.push(request.clone()).await;
    setup.wait(&post, "published").await;
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    setup.wait(&post, "pending").await;
    setup.fake.take();
    request["resent"] = true.into();
    let seen = request["deliveries"].as_array_mut().unwrap();
    seen.push(json!({ "channel": id(), "request": id() }));
    assert_eq!(setup.browser().push(request).await.0, NOT_SCHEDULED);
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["remote_id"], "toot-1");
    assert_eq!(setup.fake.count(POST), 0);
}

/// As above, but another device chose its own time first, so the new time of this one is refused.
#[tokio::test]
async fn a_time_from_another_device_does_not_hide_that_the_post_went_out() {
    for (setup, state, error) in [
        (Setup::telegram(NEWS).await, "unknown", json!(MAY_BE_THERE)),
        (Setup::new().await, "published", json!(HAD_ARRIVED)),
    ] {
        let browser = setup.browser();
        let post = setup.publish("Fresh bread", later()).await;
        let backup = setup.server.back_up().await;
        let mut request = browser.new_time(&post, &[&setup.channel], unix_now()).await;
        browser.push(request.clone()).await;
        setup.wait(&post, "published").await;
        drop(browser);

        let setup = setup.crash().await.restore(backup);
        let at = unix_now() + 7200;
        assert_eq!(setup.reschedule(&post, at).await, Value::Null);
        // That was an hour ago.
        for toot in &mut setup.fake.service().mastodon.toots {
            toot.created_at -= 3600;
        }
        request["at"] = (unix_now() - 3600).into();
        request["requested_at"] = ((unix_now() - 3600) * 1000).into();
        request["resent"] = true.into();
        assert_eq!(setup.browser().push(request).await.0, REPLACED);
        let delivery = setup.browser().outcome(&post, &setup.channel).await;
        assert_eq!(
            (&delivery["state"], &delivery["error"]),
            (&json!(state), &error)
        );
        let texts = [setup.sent_texts(), setup.texts()].concat();
        assert_eq!(texts, ["Fresh bread"]);
    }
}

/// The post went out at one of two new times, and both answers got lost. After a backup was restored, Piggy looks from the
/// earlier one on, whichever comes first.
#[tokio::test]
async fn the_earliest_of_two_lost_times_counts() {
    // Another device can have moved the restored post before. The one that went out can also be from another device than
    // the later time, so the user can have asked for it before that, and it can come first.
    for (is_moved, asked_ago, is_first, is_now) in [
        (false, 6, false, false),
        (true, 6, false, false),
        (false, 2, false, false),
        (true, 2, false, false),
        (false, 6, true, false),
        (true, 6, true, false),
        (false, 6, false, true),
        (true, 6, false, true),
        (false, 6, true, true),
        (true, 6, true, true),
    ] {
        let setup = Setup::new().await;
        let (browser, channel) = (setup.browser(), &*setup.channel);
        let post = setup.publish("Fresh bread", later()).await;
        let days_ago = "UPDATE delivery SET requested_at = requested_at - 8 * 86400 RETURNING 1";
        setup.server.sql(days_ago).await;
        let backup = setup.server.back_up().await;
        let known = setup.delivery(&post).await["request"].take();
        let mut first = browser.new_time(&post, &[channel], unix_now() + 7200).await;
        browser.push(first.clone()).await;
        let mut second = browser.new_time(&post, &[channel], unix_now()).await;
        browser.push(second.clone()).await;
        setup.wait(&post, "published").await;
        drop(browser);

        let setup = setup.crash().await.restore(backup);
        let browser = setup.browser();
        let ago = |days: i64| unix_now() - days * 86400;
        for toot in &mut setup.fake.service().mastodon.toots {
            toot.created_at = ago(5);
        }
        for (request, at, asked_at) in [(&mut first, 1, asked_ago), (&mut second, 5, 6)] {
            request["at"] = ago(at).into();
            request["requested_at"] = (ago(asked_at) * 1000).into();
            request["resent"] = true.into();
        }
        if is_now {
            second["at"] = Value::Null;
            second["requested_at"] = (ago(5) * 1000).into();
        }
        second["deliveries"][0]["earlier"] = json!([known]);
        let mut last = with_id(second.clone());
        last["at"] = (unix_now() + 3600).into();
        last["resent"] = false.into();
        last["deliveries"][0] = json!({
            "channel": setup.channel, "request": second["id"], "earlier": [first["id"], known],
        });
        setup.fake.take();
        if is_moved {
            let error = setup.reschedule(&post, unix_now() + 7200).await;
            assert_eq!(error, Value::Null);
        }
        if is_first {
            browser.push_all(&[second.clone(), first]).await;
        } else if is_moved {
            assert_eq!(browser.push(first).await.0, REPLACED);
            // Piggy finds nothing at that time.
            let was_looked_for = |delivery: &Value| delivery["doubt"]["was_looked_for"] == true;
            browser
                .wait_until(&post, &setup.channel, was_looked_for)
                .await;
        } else {
            browser.push_all(&[first, second.clone()]).await;
        }
        let is_refused = browser.push(second).await.0 != Value::Null;
        assert_eq!(is_refused, is_moved || !is_first);
        assert_ne!(browser.push(last).await.0, Value::Null);
        let delivery = browser.outcome(&post, &setup.channel).await;
        assert_eq!(
            (&delivery["state"], &delivery["remote_id"]),
            (&json!("published"), &json!("toot-1"))
        );
        assert_eq!(setup.fake.count(POST), 0);
    }
}

/// The new time got lost on its way, and then the user took the post back on another device. An agent can only change the
/// draft if there is no doubt.
#[tokio::test]
async fn a_refused_time_leaves_no_doubt_if_the_server_would_know_of_it() {
    // A server that was started since can have a backup.
    for (uptime, doubts) in [(900, 0), (0, 1)] {
        let mut stopped = Setup::new().await.crash().await;
        stopped.uptime = Duration::from_secs(uptime);
        let setup = stopped.start();
        let (browser, channel) = (setup.browser(), &*setup.channel);
        let post = setup.publish("Fresh bread", later()).await;
        let mut request = browser.new_time(&post, &[channel], unix_now()).await;
        browser.unschedule(&post, channel).await;
        request["resent"] = true.into();
        let now = request["requested_at"].as_i64().unwrap() + 60_000;
        let body = json!({ "mutations": [request], "now": now }).to_string();
        let mut response = browser.send(Method::POST, "/api/sync/push", body).await;
        let answer = json_body(&mut response).await;
        assert_eq!(answer["results"][0]["error"], NOT_SCHEDULED);
        let sql = format!("SELECT count(*) FROM post WHERE {MAY_BE_OUT}");
        assert_eq!(setup.server.sql(&sql).await, doubts);
    }
}

/// The server had got the post after the backup, and then the new time. So it knows nothing of either.
#[tokio::test]
async fn a_lost_post_is_looked_for_at_its_new_time() {
    // Piggy can have looked already when the new time arrives, or still have something else there.
    for (is_looked_for, has_other) in [(false, false), (true, false), (false, true)] {
        let setup = Setup::new().await;
        let (browser, channel) = (setup.browser(), &*setup.channel);
        let post = browser.draft("Fresh bread", &[channel]).await;
        if has_other {
            browser
                .push(publish(&post, "Fresh bread", later(), &[channel]))
                .await;
        }
        let backup = setup.server.back_up().await;
        if has_other {
            browser.unschedule(&post, channel).await;
        }
        let (old, new) = (segment(&post, "Fresh bread"), segment(&post, "Fresh cake"));
        browser
            .push(save(&post, from_ref(&old), from_ref(&new)))
            .await;
        // Nobody looks for a post that is days away from that.
        let lost = publish(
            &post,
            "Fresh cake",
            Some(unix_now() + 3 * 86400),
            &[channel],
        );
        browser.push(lost.clone()).await;
        let mut request = browser.new_time(&post, &[channel], unix_now()).await;
        browser.push(request.clone()).await;
        setup.wait(&post, "published").await;
        drop(browser);

        let setup = setup.crash().await.restore(backup);
        let (browser, channel) = (setup.browser(), &*setup.channel);
        browser.push(save(&post, &[old], &[new])).await;
        setup.fake.take();
        let mut delivery = sent(&lost, 0);
        delivery["id"] = id().into();
        let restore = with_id(json!({ "type": "restore_delivery", "delivery": delivery }));
        request["resent"] = true.into();
        if is_looked_for {
            browser.push(restore).await;
            setup.wait(&post, "failed").await;
            assert_eq!(browser.push(request).await.0, NOT_SCHEDULED);
            browser
                .push(publish(&post, "Fresh cake", None, &[channel]))
                .await;
        } else {
            browser.push_all(&[restore, request]).await;
        }
        let delivery = setup.wait(&post, "published").await;
        assert_eq!(delivery["remote_id"], "toot-1");
        assert_eq!(delivery["content"]["segments"][0]["text"], "Fresh cake");
        assert_eq!(setup.fake.count(POST), 0);
    }
}
