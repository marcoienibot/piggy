//! Posts of which Piggy does not know for sure what became of them, and answers that came too late.

use tokio::sync::oneshot;

use super::{
    fake::{self, Fake, KEY, NEW_KEY, PAGE, Reaction, works},
    media::upload_png,
    publishing::{UNSURE, connect, kill, later, publish},
    sync::{Browser, id, save, segment, with_id},
    *,
};
use crate::time::unix_now;

const REPLACED: &str = "This post was published again or got another time on another device in the meantime. Look at it again before you change it.";

impl Browser<'_> {
    /// Waits until Piggy has looked for a post that got no clear answer.
    pub async fn outcome(&self, post: &str, channel: &str) -> Value {
        let is_known = |delivery: &Value| match delivery["state"].as_str() {
            Some("unknown") => delivery["check_at"].is_null(),
            state => !matches!(state, Some("pending" | "submitting")),
        };
        self.wait_until(post, channel, is_known).await
    }
}

fn problem() -> Reaction {
    Reaction::Answer(503, &[], json!({}))
}

#[tokio::test]
async fn only_what_the_user_saw_is_changed() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let laptop = connect(&server, &fake).await;
    let phone = Browser::sign_in(&server).await;
    let publisher = server.publisher();
    let (x, l) = (
        laptop.channel("twitter").await,
        laptop.channel("linkedin").await,
    );
    let post = laptop.draft("Fresh bread", &[&x, &l]).await;
    let again = publish(&post, "Fresh bread", later(), &[&x, &l]);
    let first = publish(&post, "Fresh bread", later(), &[&x, &l]);
    laptop.push(first.clone()).await;
    for channel in [&x, &l] {
        laptop.wait(&post, channel, "scheduled").await;
        laptop.unschedule(&post, channel).await;
        laptop.wait(&post, channel, "canceled").await;
    }
    laptop.push(again.clone()).await;
    for channel in [&x, &l] {
        let delivery = laptop.wait(&post, channel, "scheduled").await;
        assert_eq!(delivery["request"], again["id"]);
    }

    // The phone was offline in the meantime.
    let seen = [&x, &l].map(|channel| json!({ "channel": channel, "request": first["id"] }));
    let unschedule = json!({ "type": "unschedule", "post": post, "deliveries": seen });
    assert_eq!(phone.push(with_id(unschedule)).await.0, REPLACED);
    laptop.wait(&post, &x, "scheduled").await;
    kill(publisher).await;
    server
        .sql("UPDATE delivery SET state = 'unknown' RETURNING 1")
        .await;
    for published in [true, false] {
        let resolve = json!({
            "type": "resolve_delivery", "post": post, "channel": x, "request": first["id"],
            "published": published,
        });
        assert_eq!(phone.push(with_id(resolve)).await.0, REPLACED);
        laptop.wait(&post, &x, "unknown").await;
    }
}

#[tokio::test]
async fn a_retry_only_looks_again_if_that_can_help() {
    let fake = Fake::start().await;
    let server = Server::with_services(services::Options {
        lookup_delay: 3600,
        ..fake.options()
    });
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;

    // The user is faster than Piggy, which was still going to look.
    let post = browser.draft("Fresh bread", &[&x]).await;
    fake.next("CreatePost", problem());
    browser
        .push(publish(&post, "Fresh bread", None, &[&x]))
        .await;
    let delivery = browser.wait(&post, &x, "unknown").await;
    assert!(delivery["check_at"].as_i64().unwrap() > unix_now() + 3500);
    assert_eq!(browser.resolve(&post, &x, false).await, Value::Null);
    browser.wait(&post, &x, "failed").await;
    fake.take();
    browser.retry(&post, "Fresh bread", &x).await;
    browser.wait(&post, &x, "scheduled").await;
    assert_eq!(fake.take(), ["CreatedPosts", "CreatePost"]);

    // Piggy has looked, and would find the same again.
    let post = browser.draft("Fresh cake", &[&x]).await;
    let twin = fake::Post::new("twin", "x1", "Fresh cake", None, "sending");
    fake.service().posts.extend([
        twin.clone(),
        fake::Post {
            id: "other".into(),
            ..twin
        },
    ]);
    fake.next("CreatePost", problem());
    browser
        .push(publish(&post, "Fresh cake", None, &[&x]))
        .await;
    browser.wait(&post, &x, "unknown").await;
    server
        .sql("UPDATE delivery SET check_at = unixepoch() WHERE state = 'unknown' RETURNING 1")
        .await;
    browser.check().await;
    browser.outcome(&post, &x).await;
    assert_eq!(browser.resolve(&post, &x, false).await, Value::Null);
    fake.take();
    browser.retry(&post, "Fresh cake", &x).await;
    browser.wait(&post, &x, "scheduled").await;
    assert_eq!(fake.take(), ["CreatePost"]);
}

#[tokio::test]
async fn the_answer_of_the_user_counts_before_the_post_is_due() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    let at = later();
    let twin = fake::Post::new("twin", "x1", "Fresh bread", at, "scheduled");
    fake.service().posts.push(twin);
    fake.next("CreatePost", Reaction::Lost);
    browser.push(publish(&post, "Fresh bread", at, &[&x])).await;
    assert_eq!(browser.outcome(&post, &x).await["error"], UNSURE);
    // Nobody would ask any more what became of it.
    assert_eq!(
        browser.resolve(&post, &x, true).await,
        "This post is not due yet. If it is there, wait until it went out, and say so then."
    );
    assert_eq!(browser.resolve(&post, &x, false).await, Value::Null);
    browser.wait(&post, &x, "failed").await;
    // Another look would find the twin again, and the post would never go out.
    fake.take();
    browser.push(publish(&post, "Fresh bread", at, &[&x])).await;
    browser.wait(&post, &x, "scheduled").await;
    assert_eq!(fake.take(), ["CreatePost"]);
}

#[tokio::test]
async fn a_post_that_nobody_looked_for_is_looked_for_once() {
    for has_looked in [false, true] {
        let fake = Fake::start().await;
        let server = Server::with_services(services::Options {
            lookup_delay: 3600,
            ..fake.options()
        });
        let browser = connect(&server, &fake).await;
        server.publisher();
        let x = browser.channel("twitter").await;
        let post = browser.draft("Fresh bread", &[&x]).await;
        fake.next("CreatePost", Reaction::Lost);
        browser
            .push(publish(&post, "Fresh bread", None, &[&x]))
            .await;
        browser.wait(&post, &x, "unknown").await;
        let path = "/api/connections/buffer";
        browser.send(Method::DELETE, path, Body::empty()).await;
        server
            .sql("UPDATE delivery SET check_at = unixepoch() RETURNING 1")
            .await;
        browser.check().await;
        let error = browser.outcome(&post, &x).await["error"].take();
        assert!(error.as_str().unwrap().starts_with("This channel is not"));

        let key = json!({ "api_key": KEY }).to_string();
        browser.send(Method::PUT, path, key).await;
        fake.take();
        if has_looked {
            let twin = fake::Post::new("twin", "x1", "Fresh bread", None, "sending");
            fake.service().posts.push(twin);
            browser.check().await;
            assert_eq!(browser.outcome(&post, &x).await["error"], UNSURE);
        }
        assert_eq!(browser.resolve(&post, &x, false).await, Value::Null);
        browser.retry(&post, "Fresh bread", &x).await;
        browser.wait(&post, &x, "scheduled").await;
        let created = usize::from(has_looked);
        assert_eq!(fake.count("CreatedPosts"), 1);
        assert_eq!(fake.count("CreatePost"), created);
    }
}

/// Two posts with the same text for the same time, and only the second one has an image, which Buffer does not say. The
/// first one arrives, and the second one does not. Taking back the second one must never delete the first one.
#[tokio::test]
async fn a_post_is_not_taken_for_another_one_with_the_same_text() {
    for is_lost in [false, true] {
        let fake = Fake::start().await;
        let server = Server::with_services(services::Options {
            lookup_delay: if is_lost { 3600 } else { 0 },
            ..fake.options()
        });
        let browser = connect(&server, &fake).await;
        server.publisher();
        let (x, image, at) = (browser.channel("twitter").await, id(), later());
        upload_png(&browser, &image).await;
        let first = browser.draft("Look", &[&x]).await;
        let (second, mut request) = browser.draft_with(&image, "", &[&x]).await;
        request["at"] = json!(at);

        let (go_on, ready) = oneshot::channel();
        fake.next("CreatePost", Reaction::Wait(ready));
        browser.push(publish(&first, "Look", at, &[&x])).await;
        fake.until("CreatePost").await;
        let arrived = fake::Post::new("first", "x1", "Look", at, "scheduled");
        fake.service().posts.push(arrived);
        fake.next("CreatePost", problem());
        if is_lost {
            go_on.send(Some(problem())).unwrap();
            browser.wait(&first, &x, "unknown").await;
            browser.push(request).await;
            browser.wait(&second, &x, "unknown").await;
            let look = format!(
                "UPDATE delivery SET check_at = unixepoch() WHERE post_id = '{second}' RETURNING 1"
            );
            server.sql(&look).await;
            browser.check().await;
            assert_eq!(browser.outcome(&second, &x).await["error"], UNSURE);
            // The user knows that the image is missing. After that, it can only be the first one.
            browser.resolve(&second, &x, false).await;
            server
                .sql("UPDATE delivery SET check_at = unixepoch() RETURNING 1")
                .await;
            browser.check().await;
        } else {
            browser.push(request).await;
            let busy = "Another post is going out on Buffer at the moment.";
            let has_to_wait =
                |delivery: &Value| delivery["error"].as_str().unwrap_or("").contains(busy);
            browser.wait_until(&second, &x, has_to_wait).await;
            let post = json!({ "__typename": "PostActionSuccess", "post": { "id": "first" } });
            let answer = json!({ "data": { "createPost": post } });
            go_on
                .send(Some(Reaction::Answer(200, &[], answer)))
                .unwrap();
            browser.wait(&first, &x, "scheduled").await;
            server
                .sql("UPDATE delivery SET check_at = unixepoch() WHERE state = 'unknown' RETURNING 1")
                .await;
            browser.check().await;
        }
        browser.wait(&second, &x, "failed").await;
        let delivery = browser.wait(&first, &x, "scheduled").await;
        assert_eq!(delivery["remote_id"], "first");
        assert_eq!(fake.texts(), ["Look"]);
    }
}

/// Nothing of the first attempt is there, so the other post does not matter.
#[tokio::test]
async fn a_retry_does_not_wait_for_another_post_without_a_reason() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    fake.next("CreatePost", problem());
    browser.retry(&post, "Fresh bread", &x).await;
    browser.wait(&post, &x, "failed").await;
    let other = browser.draft("Fresh cake", &[&x]).await;
    let (go_on, ready) = oneshot::channel();
    fake.next("CreatePost", Reaction::Wait(ready));
    browser.retry(&other, "Fresh cake", &x).await;
    browser.wait(&other, &x, "submitting").await;
    browser.retry(&post, "Fresh bread", &x).await;
    browser.wait(&post, &x, "scheduled").await;
    go_on.send(None).unwrap();
    browser.wait(&other, &x, "scheduled").await;
}

#[tokio::test]
async fn a_lost_post_can_be_one_of_very_many() {
    // Of the others, all were created before this one, or all after it.
    for (minutes, state) in [(-1, "unknown"), (1, "scheduled")] {
        let fake = Fake::start().await;
        let server = Server::with_services(fake.options());
        let browser = connect(&server, &fake).await;
        server.publisher();
        let x = browser.channel("twitter").await;
        let others = (0..PAGE).map(|number| fake::Post {
            created_at: unix_now() + minutes * 60,
            ..fake::Post::new(&number.to_string(), "x1", "Bye", later(), "scheduled")
        });
        fake.service().posts.extend(others);
        let post = browser.draft("Fresh bread", &[&x]).await;
        fake.next("CreatePost", Reaction::Lost);
        browser
            .push(publish(&post, "Fresh bread", None, &[&x]))
            .await;
        let delivery = browser.outcome(&post, &x).await;
        assert_eq!(delivery["state"], state, "{delivery}");
    }
}

#[tokio::test]
async fn a_lost_post_can_be_moved_in_postiz() {
    let unsure = "Postiz has a post with this text or at this time, but Piggy cannot tell whether it is this one. Look in the schedule of Postiz and on the channel, and then say here what you found.";
    for (days, state, error) in [
        (0, "scheduled", Value::Null),
        (40, "unknown", json!(unsure)),
    ] {
        let fake = Fake::start().await;
        let server = Server::with_services(fake.options());
        let browser = Browser::first(&server).await;
        browser.connect_postiz(&fake).await;
        let bluesky = browser.channel("bluesky").await;
        // Postiz writes HTML in its own way.
        let text = "1 < 2\n\nBread & butter";
        let post = browser.draft(text, &[&bluesky]).await;
        let (go_on, ready) = oneshot::channel();
        fake.next("POST /posts", Reaction::Lost);
        fake.next("GET /posts", Reaction::Wait(ready));
        browser
            .push(publish(&post, text, later(), &[&bluesky]))
            .await;
        fake.until("GET /posts").await;
        fake.service().posts[0].due_at += days * 86_400;
        go_on.send(None).unwrap();
        let delivery = browser.outcome(&post, &bluesky).await;
        assert_eq!(delivery["state"], state);
        assert_eq!(delivery["error"], error);
    }
}

#[tokio::test]
async fn an_error_of_postiz_does_not_always_mean_that_nothing_is_online() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    browser.connect_postiz(&fake).await;
    let bluesky = browser.channel("bluesky").await;
    let link = "https://example.com/1";
    let unconfirmed = "Your post was sent to Bluesky, but we couldn't confirm it was published. Please check your Bakery account before posting again to avoid duplicates.";
    let reconnect =
        "We couldn't post to Bluesky because your Bakery channel needs to be reconnected.";
    let disabled = "We couldn't post to Bluesky because your Bakery channel is disabled.";
    let maybe = "X may have already published this post, please check your account before posting again to avoid duplicates";
    let not_confirmed = "Postiz sent it, but could not confirm that it was published. Look in the schedule of Postiz and on the channel, and then say here what you found.";
    let cases = [
        (
            Some("The reply is too long"),
            Some(link),
            "published",
            "Postiz had a problem with it, so a part of it, such as a reply, may be missing. It says: The reply is too long",
        ),
        (
            None,
            Some(link),
            "published",
            "Postiz had a problem with it, so a part of it, such as a reply, may be missing.",
        ),
        (Some(unconfirmed), None, "unknown", not_confirmed),
        (Some(maybe), None, "unknown", not_confirmed),
        (
            Some(reconnect),
            None,
            "unknown",
            "Postiz says: We couldn't post to Bluesky because your Bakery channel needs to be reconnected. It says the same if the post is online, but it could not check that. Look in the schedule of Postiz and on the channel, and then say here what you found.",
        ),
        (
            Some(disabled),
            None,
            "failed",
            "Postiz could not publish it: We couldn't post to Bluesky because your Bakery channel is disabled.",
        ),
        (
            None,
            None,
            "unknown",
            "Postiz had a problem with it and does not say which, so it may be online anyway. Look in the schedule of Postiz and on the channel, and then say here what you found.",
        ),
        (
            Some("The text is too long"),
            None,
            "failed",
            "Postiz could not publish it: The text is too long",
        ),
    ];
    let mut posts = Vec::new();
    for (error, url, ..) in &cases {
        let post = browser.draft("Fresh bread", &[&bluesky]).await;
        browser
            .push(publish(&post, "Fresh bread", None, &[&bluesky]))
            .await;
        browser.wait(&post, &bluesky, "scheduled").await;
        posts.push(post);
        let mut service = fake.service();
        let last = service.posts.last_mut().unwrap();
        last.status = "ERROR".into();
        last.error = error.map(Into::into);
        last.link = url.map(Into::into);
    }
    browser.check().await;
    for (post, (_, url, state, error)) in posts.iter().zip(cases) {
        let delivery = browser.wait(post, &bluesky, state).await;
        assert_eq!(
            (&delivery["url"], &delivery["error"]),
            (&json!(url), &json!(error))
        );
    }
}

#[tokio::test]
async fn a_post_in_several_communities_links_to_the_first() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    browser.connect_postiz(&fake).await;
    let bluesky = browser.channel("bluesky").await;
    let post = browser.draft("Fresh bread", &[&bluesky]).await;
    browser
        .push(publish(&post, "Fresh bread", None, &[&bluesky]))
        .await;
    browser.wait(&post, &bluesky, "scheduled").await;
    let links = "https://example.com/a,b,https://example.com/c";
    fake.service().posts[0].status = "PUBLISHED".into();
    fake.service().posts[0].link = Some(links.into());
    browser.check().await;
    let delivery = browser.wait(&post, &bluesky, "published").await;
    assert_eq!(delivery["url"], "https://example.com/a,b");
}

#[tokio::test]
async fn a_post_that_goes_out_in_parts_can_be_online_in_part() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    browser.connect_postiz(&fake).await;
    let bluesky = browser.channel("bluesky").await;
    for (settings, state) in [
        (
            "UPDATE delivery SET content = json_set(content, '$.settings.subreddit', json('[1]')) RETURNING 1",
            "failed",
        ),
        (
            "UPDATE delivery SET content = json_set(content, '$.settings.subreddit', json('[1, 2]')) RETURNING 1",
            "unknown",
        ),
        (
            "UPDATE delivery SET content = json_set(content, '$.settings.post_type', 'story',
                '$.segments[0].media', json('[{\"id\":\"0197f3a0-0000-7000-8000-000000000001\",\"alt_text\":\"\"}]')) RETURNING 1",
            "failed",
        ),
        (
            "UPDATE delivery SET content = json_set(content, '$.settings.post_type', 'story',
                '$.segments[0].media', json('[{\"id\":\"0197f3a0-0000-7000-8000-000000000001\",\"alt_text\":\"\"},
                    {\"id\":\"0197f3a0-0000-7000-8000-000000000002\",\"alt_text\":\"\"}]')) RETURNING 1",
            "unknown",
        ),
    ] {
        let post = browser.draft("Fresh bread", &[&bluesky]).await;
        browser
            .push(publish(&post, "Fresh bread", None, &[&bluesky]))
            .await;
        browser.wait(&post, &bluesky, "scheduled").await;
        server.sql(settings).await;
        let last = fake.service().posts.len() - 1;
        fake.service().posts[last].status = "ERROR".into();
        fake.service().posts[last].error = Some("You are banned here".into());
        browser.check().await;
        let error = browser.wait(&post, &bluesky, state).await["error"].take();
        assert!(error.as_str().unwrap().contains("You are banned here"));
    }
}

#[tokio::test]
async fn a_reply_can_fail_after_the_first_post_is_published() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    browser.connect_postiz(&fake).await;
    let bluesky = browser.channel("bluesky").await;
    let seq = || server.app.latest_seq.borrow().unwrap();
    for (texts, is_followed) in [(vec!["One"], false), (vec!["One", "Two"], true)] {
        let post = id();
        let segments: Vec<Value> = texts.iter().map(|text| segment(&id(), text)).collect();
        let add = json!({ "type": "save_channels", "post": post, "add": [bluesky], "remove": [] });
        browser
            .push_all(&[save(&post, &[], &segments), with_id(add)])
            .await;
        let mut request = publish(&post, "", None, &[&bluesky]);
        let content = segments
            .iter()
            .map(|segment| json!({ "id": segment["id"], "text": segment["text"], "media": [] }));
        request["deliveries"][0]["segments"] = content.collect();
        browser.push(request).await;
        browser.wait(&post, &bluesky, "scheduled").await;

        let link = "https://example.com/1";
        let last = fake.service().posts.len() - 1;
        fake.service().posts[last].status = "PUBLISHED".into();
        fake.service().posts[last].link = Some(link.into());
        browser.check().await;
        let delivery = browser.wait(&post, &bluesky, "published").await;
        assert_eq!(delivery["error"], Value::Null);
        assert_eq!(!delivery["check_at"].is_null(), is_followed);

        // Neither the same answer nor none is worth a new seq.
        let before = seq();
        if is_followed {
            for status in [StatusCode::NO_CONTENT, StatusCode::BAD_GATEWAY] {
                if status == StatusCode::BAD_GATEWAY {
                    fake.next("GET /posts", problem());
                }
                server
                    .sql("UPDATE delivery SET check_at = 1 WHERE check_at IS NOT NULL RETURNING 1")
                    .await;
                assert_eq!(browser.check().await.status(), status);
            }
        }
        assert_eq!(seq(), before);
        assert_eq!(browser.delivery(&post, &bluesky).await, Some(delivery));

        fake.service().posts[last].status = "ERROR".into();
        fake.service().posts[last].error = Some("The video is too long".into());
        browser.check().await;
        let delivery = browser.wait(&post, &bluesky, "published").await;
        let partly = "Postiz had a problem with it, so a part of it, such as a reply, may be missing. It says: The video is too long";
        let expected = if is_followed {
            json!(partly)
        } else {
            Value::Null
        };
        assert_eq!(delivery["error"], expected);
        assert_eq!(delivery["url"], link);
        assert_eq!(delivery["check_at"], Value::Null);
    }
}

#[tokio::test]
async fn the_last_question_about_replies_can_stay_without_an_answer() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    browser.connect_postiz(&fake).await;
    let bluesky = browser.channel("bluesky").await;
    let post = browser.draft("One", &[&bluesky]).await;
    browser.push(publish(&post, "One", None, &[&bluesky])).await;
    browser.wait(&post, &bluesky, "scheduled").await;
    server
        .sql(
            "UPDATE delivery SET state = 'published', check_at = unixepoch(), requested_at = unixepoch() - 7200,
             submitted_at = unixepoch() - 7200 RETURNING 1",
        )
        .await;
    // It can be asked again and again, but Piggy does not do that.
    fake.next(
        "GET /posts",
        Reaction::Answer(429, &[("Retry-After", "1")], json!({})),
    );
    browser.check().await;
    let delivery = browser.wait(&post, &bluesky, "published").await;
    assert_eq!(delivery["check_at"], Value::Null);
    let error = delivery["error"].as_str().unwrap();
    assert!(
        error.starts_with(
            "The first post is published, but Piggy could not find out whether the replies are."
        ),
        "{error}"
    );
}

#[tokio::test]
async fn the_user_does_not_wait_for_a_post_that_is_taken_back() {
    let fake = Fake::start().await;
    let server = Server::with_services(services::Options {
        lookup_delay: 3600,
        ..fake.options()
    });
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    browser
        .push(publish(&post, "Fresh bread", later(), &[&x]))
        .await;
    browser.wait(&post, &x, "scheduled").await;
    fake.next("Statuses", works());
    fake.next("DeletePost", problem());
    fake.next("Statuses", problem());
    browser.unschedule(&post, &x).await;
    browser.wait(&post, &x, "unknown").await;
    browser.check().await;
    browser.wait(&post, &x, "canceled").await;
    assert_eq!(fake.texts(), [""; 0]);
}

#[tokio::test]
async fn an_error_of_buffer_is_a_refusal_only_if_nothing_can_have_happened() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let unclear = ["CreatePost", "CreatedPosts"].as_slice();
    let refused = ["CreatePost"].as_slice();
    for (status, code, requests) in [
        (200, "GATEWAY_TIMEOUT", unclear),
        (200, "UNEXPECTED", unclear),
        (200, "SOMETHING_NEW", unclear),
        (200, "BAD_USER_INPUT", refused),
        (200, "NOT_FOUND", refused),
        (200, "FORBIDDEN", refused),
        (400, "SOMETHING_NEW", refused),
    ] {
        let post = browser.draft("Fresh bread", &[&x]).await;
        let error = json!({ "message": "Sorry", "extensions": { "code": code } });
        let answer = json!({ "data": null, "errors": [error] });
        fake.next("CreatePost", Reaction::Answer(status, &[], answer));
        browser
            .push(publish(&post, "Fresh bread", None, &[&x]))
            .await;
        browser.wait(&post, &x, "failed").await;
        assert_eq!(fake.take(), requests, "{status} {code}");
    }
}

#[tokio::test]
async fn a_post_is_not_sent_with_a_connection_that_changed_during_its_upload() {
    let new_key = json!({ "api_key": NEW_KEY });
    for (method, path, body, state) in [
        (Method::PUT, "", new_key, "scheduled"),
        (Method::POST, "/refresh", Value::Null, "failed"),
        (Method::DELETE, "", Value::Null, "failed"),
    ] {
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
        fake.service().channels[0]["isDisconnected"] = (path == "/refresh").into();
        let path = format!("/api/connections/buffer{path}");
        let response = browser.send(method, &path, body.to_string()).await;
        assert!(response.status().is_success());
        go_on.send(None).unwrap();
        browser.wait(&post, &x, state).await;
        if state == "scheduled" {
            let last = fake.service().requests.pop().unwrap();
            assert_eq!(last.name, "CreatePost");
            assert_eq!(last.headers["authorization"], format!("Bearer {NEW_KEY}"));
        }
        assert_eq!(fake.count("CreatePost"), 0);
    }
}

#[tokio::test]
async fn a_late_answer_says_nothing_about_a_new_key() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    let (go_on, ready) = oneshot::channel();
    fake.next("CreatePost", Reaction::Wait(ready));
    browser.retry(&post, "Fresh bread", &x).await;
    fake.until("CreatePost").await;
    let new_key = json!({ "api_key": NEW_KEY });
    let response = browser.connect("buffer", new_key).await;
    assert_eq!(response.status(), StatusCode::OK);
    let revoked = Reaction::Answer(401, &[], json!({}));
    go_on.send(Some(revoked)).unwrap();
    browser.wait(&post, &x, "failed").await;
    assert_eq!(browser.connections().await["buffer"]["error"], Value::Null);
}
