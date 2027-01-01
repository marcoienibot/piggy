//! What can be different for each channel of a post.

use super::{
    fake::Fake,
    media::upload_png,
    publishing::{connect, publish},
    sync::{Browser, delete, id, save, segment, with_id},
    *,
};

impl Browser<'_> {
    async fn post(&self, post: &str) -> Value {
        let mut posts = self.rows("post").await.into_iter();
        posts.find(|(id, _)| id == post).unwrap().1
    }
}

fn select(post: &str, add: &[&str], remove: &[&str]) -> Value {
    with_id(json!({ "type": "save_channels", "post": post, "add": add, "remove": remove }))
}

/// `None` is the shared text.
fn vary(post: &str, channel: &str, base: Option<Value>, segments: Option<Value>) -> Value {
    with_id(json!({
        "type": "save_variant", "post": post, "channel": channel, "base": base, "segments": segments,
    }))
}

fn set(post: &str, channel: &str, settings: Value) -> Value {
    with_id(
        json!({ "type": "save_settings", "post": post, "channel": channel, "settings": settings }),
    )
}

#[tokio::test]
async fn two_browsers_select_channels() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let laptop = connect(&server, &fake).await;
    let phone = Browser::sign_in(&server).await;
    let (x, l) = (
        laptop.channel("twitter").await,
        laptop.channel("linkedin").await,
    );
    let m = laptop.channel("mastodon").await;

    let post = laptop.draft("Fresh bread", &[&x, &l]).await;
    phone.push(select(&post, &[&m, &x], &[&l])).await;
    let (error, row) = laptop.push(select(&post, &[&x], &[])).await;
    assert_eq!(
        (error, &row["data"]["channels"]),
        (Value::Null, &json!([x, m]))
    );

    let unknown = id();
    let (error, row) = laptop.push(select(&post, &[&unknown, &l], &[])).await;
    assert_eq!(
        error,
        "A channel was left out, because it is not connected any more."
    );
    assert_eq!(row["data"]["channels"], json!([x, m, l]));

    // Selecting a channel says that the post is still wanted.
    laptop
        .push(delete(&post, &[segment(&post, "Fresh bread")]))
        .await;
    let (_, row) = phone.push(select(&post, &[], &[&l])).await;
    assert_eq!(row["data"]["deleted_at"], Value::Null);
    let (error, _) = phone.push(select(&unknown, &[&l], &[])).await;
    assert_eq!(error, "This post is no longer on the server.");
}

#[tokio::test]
async fn a_channel_can_have_a_text_of_its_own() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let laptop = connect(&server, &fake).await;
    let phone = Browser::sign_in(&server).await;
    let x = laptop.channel("twitter").await;
    let post = laptop.draft("Fresh bread", &[&x]).await;
    let (own, other) = (id(), id());
    let text = |id: &str, text: &str| Some(json!([segment(id, text)]));
    let own_text = async || {
        let post = laptop.post(&post).await;
        post["variants"][&x]["segments"][0]["text"].clone()
    };

    // It is edited like the shared text, which stays as it is.
    laptop
        .push(vary(&post, &x, None, text(&own, "Good day")))
        .await;
    laptop
        .push(vary(
            &post,
            &x,
            text(&own, "Good day"),
            text(&own, "Good day!"),
        ))
        .await;
    phone
        .push(vary(
            &post,
            &x,
            text(&own, "Good day"),
            text(&own, "A Good day"),
        ))
        .await;
    assert_eq!(own_text().await, "A Good day!");
    assert_eq!(
        laptop.post(&post).await["segments"][0]["text"],
        "Fresh bread"
    );

    // A conflict keeps both, also if both began at the same time.
    for (browser, new) in [(&laptop, "A Great day!"), (&phone, "A Bad day!")] {
        browser
            .push(vary(&post, &x, text(&own, "A Good day!"), text(&own, new)))
            .await;
    }
    phone
        .push(vary(&post, &x, None, text(&other, "Good bye")))
        .await;
    let row = laptop.post(&post).await;
    assert_eq!(own_text().await, "A Great day!");
    let copies: Vec<(&Value, &Value)> = row["copies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (&c["of"], &c["text"]))
        .collect();
    assert_eq!(
        copies,
        [
            (&json!(own), &json!("A Bad day!")),
            (&json!(own), &json!("Good bye"))
        ]
    );

    // Nobody drops a text that they did not see.
    let (error, _) = phone
        .push(vary(&post, &x, text(&own, "A Good day!"), None))
        .await;
    assert_eq!(
        error,
        "This text was kept, because it was changed on another device."
    );
    let (error, row) = phone
        .push(vary(&post, &x, text(&own, "A Great day!"), None))
        .await;
    assert_eq!((error, &row["data"]["variants"]), (Value::Null, &json!({})));

    // An edit wins over that.
    laptop
        .push(vary(
            &post,
            &x,
            text(&own, "A Good day!"),
            text(&own, "A Good week!"),
        ))
        .await;
    assert_eq!(own_text().await, "A Good week!");
}

#[tokio::test]
async fn a_text_that_was_cleared_for_a_channel_does_not_come_back() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let laptop = connect(&server, &fake).await;
    let phone = Browser::sign_in(&server).await;
    let x = laptop.channel("twitter").await;
    let post = laptop.draft("Fresh bread", &[&x]).await;
    let (own, other) = (id(), id());
    let text = |id: &str, text: &str| Some(json!([segment(id, text)]));

    // One that was blank from the beginning gives way to any other.
    laptop.push(vary(&post, &x, None, text(&other, ""))).await;
    phone
        .push(vary(&post, &x, None, text(&own, "Good day")))
        .await;
    let row = laptop.post(&post).await;
    assert_eq!(
        row["variants"][&x]["segments"],
        json!(text(&own, "Good day"))
    );
    assert_eq!(row["copies"], json!([]));

    let clear = vary(&post, &x, text(&own, "Good day"), text(&own, ""));
    laptop.push(clear).await;
    let edit = vary(&post, &x, text(&own, "Good day"), text(&own, "Great day"));
    phone.push(edit).await;
    let row = laptop.post(&post).await;
    assert_eq!(row["variants"][&x]["segments"], json!(text(&own, "")));
    assert_eq!(row["copies"][0]["text"], "Great day");
}

#[tokio::test]
async fn settings_are_changed_one_by_one() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let laptop = connect(&server, &fake).await;
    let phone = Browser::sign_in(&server).await;
    let x = laptop.channel("twitter").await;
    let post = laptop.draft("Fresh bread", &[&x]).await;

    laptop
        .push(set(&post, &x, json!({ "one": 1, "two": { "deep": true } })))
        .await;
    phone
        .push(set(&post, &x, json!({ "one": null, "three": 3 })))
        .await;
    let mut reminder = set(&post, &x, json!({}));
    reminder["reminder"] = true.into();
    let (_, row) = phone.push(reminder.clone()).await;
    assert_eq!(
        row["data"]["variants"],
        json!({ &x: { "segments": null, "settings": { "two": { "deep": true }, "three": 3 }, "reminder": true } })
    );
    reminder["id"] = id().into();
    reminder["reminder"] = Value::Null;
    phone.push(reminder).await;
    let (_, row) = phone
        .push(set(&post, &x, json!({ "two": null, "three": null })))
        .await;
    assert_eq!(row["data"]["variants"], json!({}));

    let long = set(&post, &x, json!({ "text": "a".repeat(100_000) }));
    assert_eq!(
        laptop.push(long).await.0,
        "These settings are too long to be saved."
    );
}

#[tokio::test]
async fn files_stay_while_a_channel_or_a_delivery_shows_them() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    let (own, image) = (id(), id());
    upload_png(&browser, &image).await;
    let with_image = json!([{ "id": own, "text": "Look", "media_ids": [image] }]);
    browser
        .push(vary(&post, &x, None, Some(with_image.clone())))
        .await;
    let clean_up = async || {
        // The first time finds what is unused, and the second time deletes it.
        for _ in 0..2 {
            browser.catch_up().await;
            server.clean_up().await;
        }
    };
    clean_up().await;
    assert_eq!(server.sql("SELECT count(*) FROM media").await, 1);

    // The user takes the image away after publishing. What went out still shows it.
    let mut request = publish(&post, "Look", None, &[&x]);
    request["deliveries"][0]["segments"] =
        json!([{ "id": own, "text": "Look", "media": [{ "id": image, "alt_text": "" }] }]);
    browser.push(request).await;
    assert_eq!(
        browser.wait(&post, &x, "pending").await["error"],
        Value::Null
    );
    server
        .sql("UPDATE delivery SET state = 'published' RETURNING 1")
        .await;
    browser.push(vary(&post, &x, Some(with_image), None)).await;
    clean_up().await;
    assert_eq!(server.sql("SELECT count(*) FROM media").await, 1);

    // Everything goes with the post.
    let (error, _) = browser
        .push(delete(&post, &[segment(&post, "Fresh bread")]))
        .await;
    assert_eq!(error, Value::Null);
    server
        .sql("UPDATE post SET deleted_at = 0 RETURNING 1")
        .await;
    clean_up().await;
    clean_up().await;
    let left = "SELECT (SELECT count(*) FROM delivery) + (SELECT count(*) FROM media)";
    assert_eq!(server.sql(left).await, 0);
    assert!(browser.rows("delivery").await.is_empty());
}

#[tokio::test]
async fn an_old_browser_can_still_save() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    browser.push(set(&post, &x, json!({ "one": 1 }))).await;
    let edit = save(
        &post,
        &[segment(&post, "Fresh bread")],
        &[segment(&post, "Fresh cake")],
    );
    let (_, row) = browser.push(edit).await;
    assert_eq!(row["data"]["channels"], json!([x]));
    assert_eq!(row["data"]["variants"][&x]["settings"], json!({ "one": 1 }));
}

#[tokio::test]
async fn a_post_with_an_unseen_text_for_a_channel_is_not_deleted() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    let (own, image) = (id(), id());
    upload_png(&browser, &image).await;
    let text = json!([{ "id": own, "text": "Look", "media_ids": [image] }]);
    browser
        .push(vary(&post, &x, None, Some(text.clone())))
        .await;
    browser
        .push(with_id(json!({
            "type": "save_alt_text", "media": image, "post": post, "base": "", "text": "A loaf",
        })))
        .await;
    let delete = async |variants: Value, alt_texts: Value| {
        let mut delete = delete(&post, &[segment(&post, "Fresh bread")]);
        delete["variants"] = variants;
        delete["alt_texts"] = alt_texts;
        browser.push(delete).await.0
    };
    let refused = "This post was not deleted, because it was changed on another device.";
    let old = json!([{ "id": own, "text": "Loo", "media_ids": [image] }]);
    let alt_texts = json!({ &image: "A loaf" });
    assert_eq!(delete(json!({}), alt_texts.clone()).await, refused);
    assert_eq!(delete(json!({ &x: old }), alt_texts.clone()).await, refused);
    assert_eq!(delete(json!({ &x: text }), json!({})).await, refused);
    assert_eq!(delete(json!({ &x: text }), alt_texts).await, Value::Null);
}

#[tokio::test]
async fn the_user_hears_which_text_for_a_channel_lost_its_images() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let x = browser.channel("twitter").await;
    let (shared, own) = (id(), id());
    for image in [&shared, &own] {
        upload_png(&browser, image).await;
    }
    let lost = "Another device wrote a text for this channel at the same time. Your text was kept as a copy, but its images and videos were left out.";
    for (image, error) in [(&shared, Value::Null), (&own, json!(lost))] {
        let post = browser.draft("Fresh bread", &[&x]).await;
        let write = |text: &str, image: &str| {
            let text = json!([{ "id": id(), "text": text, "media_ids": [image] }]);
            vary(&post, &x, None, Some(text))
        };
        assert_eq!(browser.push(write("One", &shared)).await.0, Value::Null);
        let (answer, row) = browser.push(write("Two", image)).await;
        assert_eq!(answer, error);
        assert_eq!(row["data"]["copies"][0]["text"], "Two");
    }
}
