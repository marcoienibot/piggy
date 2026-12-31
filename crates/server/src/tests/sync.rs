//! Browsers here are sessions that push and pull, and keep nothing. What they store is up to each test.

use std::slice::from_ref;

use futures_util::{FutureExt, StreamExt};

use super::{
    fake::Fake,
    media::upload_png,
    publishing::{connect, later, publish},
    *,
};
use crate::{id::Id, sync::apply, time::unix_now};

impl Server {
    pub fn browser(&self, cookie: &str) -> Browser<'_> {
        Browser {
            server: self,
            cookie: cookie.to_owned(),
        }
    }
}

/// A signed-in browser.
pub struct Browser<'a> {
    pub server: &'a Server,
    pub cookie: String,
}

impl<'a> Browser<'a> {
    /// Sets the server up.
    pub async fn first(server: &'a Server) -> Self {
        let cookie = cookie(&server.set_up().await);
        Self { server, cookie }
    }

    pub async fn sign_in(server: &'a Server) -> Self {
        let cookie = cookie(&server.sign_in(PASSWORD).await);
        Self { server, cookie }
    }

    pub async fn send(&self, method: Method, path: &str, body: impl Into<Body>) -> Response<Body> {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::ORIGIN, ORIGIN)
            .header(header::COOKIE, &self.cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.into())
            .unwrap();
        self.server.send(request).await
    }

    /// The whole answer to a push.
    pub async fn push_all(&self, mutations: &[Value]) -> Value {
        let body = json!({ "mutations": mutations }).to_string();
        let mut response = self.send(Method::POST, "/api/sync/push", body).await;
        assert_eq!(response.status(), StatusCode::OK);
        json_body(&mut response).await
    }

    /// The error of a mutation, or null, and the row it changed.
    pub async fn push(&self, mutation: Value) -> (Value, Value) {
        let mut answer = self.push_all(&[mutation]).await;
        (
            answer["results"][0]["error"].take(),
            answer["rows"][0].take(),
        )
    }

    pub async fn pull(&self, since: i64, idle: bool) -> (Vec<Value>, i64) {
        let path = format!("/api/sync/pull?since={since}&idle={idle}");
        let mut response = self.send(Method::GET, &path, Body::empty()).await;
        assert_eq!(response.status(), StatusCode::OK);
        let mut answer = json_body(&mut response).await;
        let Value::Array(rows) = answer["rows"].take() else {
            panic!("{answer}");
        };
        (rows, answer["seq"].as_i64().unwrap())
    }

    /// Fetches everything, with nothing left to send. This is what lets the server forget things.
    pub async fn catch_up(&self) {
        let (_, seq) = self.pull(0, false).await;
        assert_eq!(self.pull(seq, true).await, (vec![], seq));
    }
}

pub fn id() -> String {
    Id::new().to_string()
}

pub fn with_id(mut change: Value) -> Value {
    change["id"] = id().into();
    change
}

pub fn segment(id: &str, text: &str) -> Value {
    json!({ "id": id, "text": text, "media_ids": [] })
}

pub fn save(post: &str, base: &[Value], segments: &[Value]) -> Value {
    with_id(json!({ "type": "save_post", "post": post, "base": base, "segments": segments }))
}

pub fn delete(post: &str, segments: &[Value]) -> Value {
    with_id(json!({ "type": "delete_post", "post": post, "segments": segments }))
}

/// The texts of a post, then the texts of its copies.
fn texts(row: &Value) -> (Vec<&str>, Vec<&str>) {
    let texts = |list: &'static str| -> Vec<&str> {
        let list = row["data"][list].as_array().unwrap().iter();
        list.map(|item| item["text"].as_str().unwrap()).collect()
    };
    (texts("segments"), texts("copies"))
}

/// Posts with one segment that has the same id as the post.
async fn edit(browser: &Browser<'_>, post: &str, base: &str, text: &str) -> Value {
    let mutation = save(post, &[segment(post, base)], &[segment(post, text)]);
    let (error, row) = browser.push(mutation).await;
    assert_eq!(error, Value::Null);
    row
}

#[tokio::test]
async fn a_post_reaches_the_other_browser() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    let (post, first) = (id(), id());

    let (error, row) = laptop
        .push(save(&post, &[], &[segment(&first, "Hi")]))
        .await;
    assert_eq!(error, Value::Null);
    let data = json!({
        "segments": [{ "id": first, "text": "Hi", "media_ids": [] }],
        "copies": [],
        "channels": [],
        "variants": {},
        "origin": null,
        "edited_at": row["data"]["edited_at"],
        "deleted_at": null,
    });
    assert_eq!(
        row,
        json!({ "entity": "post", "id": post, "seq": 1, "data": data })
    );
    assert_eq!(phone.pull(0, false).await, (vec![row], 1));
    assert_eq!(phone.pull(1, false).await, (vec![], 1));
}

#[tokio::test]
async fn sending_again_gives_the_same_answer_and_changes_nothing() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let (post, first) = (id(), id());
    let unseen = [segment(&first, "never seen")];
    let mutations = [
        save(&post, &[], &[segment(&first, "Hi")]),
        delete(&post, &unseen),
        save(&post, &[segment(&first, "")], &[segment(&first, "Ho")]),
    ];

    let answer = browser.push_all(&mutations).await;
    assert_eq!(texts(&answer["rows"][0]), (vec!["Hi"], vec!["Ho"]));
    assert_eq!(answer["results"][1]["id"], mutations[1]["id"]);
    assert!(answer["results"][1]["error"].is_string());
    assert_eq!(browser.push_all(&mutations).await, answer);
}

#[tokio::test]
async fn edits_of_two_offline_browsers_are_merged() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    let post = id();
    edit(&laptop, &post, "", "We launch on Monday.").await;

    edit(
        &laptop,
        &post,
        "We launch on Monday.",
        "We launch it on Monday.",
    )
    .await;
    let row = edit(
        &phone,
        &post,
        "We launch on Monday.",
        "We launch on Tuesday.",
    )
    .await;
    assert_eq!(texts(&row), (vec!["We launch it on Tuesday."], vec![]));
    assert_eq!(laptop.pull(2, false).await.0, [row]);
}

#[tokio::test]
async fn a_text_that_cannot_be_merged_becomes_a_copy() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    let post = id();
    edit(&laptop, &post, "", "Good day").await;

    edit(&laptop, &post, "Good day", "Good evening").await;
    let row = edit(&phone, &post, "Good day", "Good night").await;
    assert_eq!(texts(&row), (vec!["Good evening"], vec!["Good night"]));
    assert_eq!(row["data"]["copies"][0]["of"], *post);

    // The phone goes on before it has the answer, while the laptop discards what it saw.
    let mut discard = save(
        &post,
        &[segment(&post, "Good evening")],
        &[segment(&post, "Good evening")],
    );
    discard["drop_copies"] = json!([row["data"]["copies"][0]["id"]]);
    edit(&phone, &post, "Good night", "Good night all").await;
    let (_, row) = laptop.push(discard).await;
    assert_eq!(texts(&row), (vec!["Good evening"], vec!["Good night all"]));

    // The same text is not kept twice, and whoever only saw the old copy cannot discard the new one.
    let seen = row["data"]["copies"][0]["id"].clone();
    let row = edit(&phone, &post, "", "Good night all").await;
    assert_eq!(texts(&row), (vec!["Good evening"], vec!["Good night all"]));
    assert_ne!(row["data"]["copies"][0]["id"], seen);

    // Nor is it kept if it becomes the text that won.
    let row = edit(&phone, &post, "Good night all", "Good evening").await;
    assert_eq!(texts(&row), (vec!["Good evening"], vec![]));
    edit(&phone, &post, "", "Good night all").await;
    let row = edit(&laptop, &post, "Good evening", "Good night all").await;
    assert_eq!(texts(&row), (vec!["Good night all"], vec![]));
    edit(&laptop, &post, "Good night all", "Good evening").await;
    let row = edit(&phone, &post, "", "Good night all").await;

    // The user puts the copy back.
    let mut restore = save(
        &post,
        &[segment(&post, "Good evening")],
        &[segment(&post, "Good night all")],
    );
    restore["drop_copies"] = json!([row["data"]["copies"][0]["id"]]);
    let (error, row) = phone.push(restore).await;
    assert_eq!(error, Value::Null);
    assert_eq!(texts(&row), (vec!["Good night all"], vec![]));
}

/// Makes the last edit of all posts one from long ago, and returns when that was.
pub async fn forget_edits(server: &Server) -> i64 {
    let forget =
        |conn: &mut rusqlite::Connection| conn.execute("UPDATE post SET edited_at = 1000", ());
    server.app.db.call(forget).await.unwrap();
    1000
}

#[tokio::test]
async fn only_what_the_user_changes_in_a_post_is_an_edit() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let channel = browser.channel("twitter").await;
    let [post, own, image, other] = [id(), id(), id(), id()];
    for image in [&image, &other] {
        upload_png(&browser, image).await;
    }
    let shown = json!({ "id": post, "text": "Hi", "media_ids": [image, other] });
    let shown = [shown];
    let change = |kind: &str, fields: Value| {
        let mut change = with_id(json!({ "type": kind, "post": post, "channel": channel }));
        change
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        change
    };
    let add = json!({ "add": [channel], "remove": [] });
    let text = json!({ "base": null, "segments": [segment(&own, "Ho")] });
    let settings = json!({ "settings": { "title": "Pig" } });
    let alt_text = json!({ "media": image, "base": "", "text": "A pig" });
    let by_ai = json!({ "media": other, "base": "", "text": "A cow", "by_ai": true });
    let seen = json!({
        "segments": shown, "variants": { &channel: [segment(&own, "Ho")] }, "alt_texts": { &image: "A pig" },
    });
    for (what, change, is_edit) in [
        ("a new post", save(&post, &[], &shown), true),
        ("the same text", save(&post, &shown, &shown), false),
        ("a channel", change("save_channels", add.clone()), true),
        ("the same channel", change("save_channels", add), false),
        ("the text of a channel", change("save_variant", text), true),
        ("a setting", change("save_settings", settings), true),
        ("an alt text", change("save_alt_text", alt_text), true),
        ("one of the AI", change("save_alt_text", by_ai), false),
        ("a deletion", change("delete_post", seen), false),
        ("its undo", save(&post, &shown, &shown), false),
        (
            "publishing",
            publish(&post, "Ho", later(), &[&channel]),
            false,
        ),
    ] {
        let long_ago = forget_edits(&server).await;
        let before = unix_now();
        let answer = browser.push_all(&[change]).await;
        assert_eq!(answer["results"][0]["error"], Value::Null, "{what}");
        let (_, data) = browser.rows("post").await.remove(0);
        let edited_at = data["edited_at"].as_i64().unwrap();
        assert_eq!(edited_at != long_ago, is_edit, "{what}");
        assert!(!is_edit || edited_at >= before, "{what}");
        assert_eq!(data["deleted_at"].is_null(), what != "a deletion");
    }
}

#[tokio::test]
async fn a_changed_post_is_not_deleted_and_an_edit_brings_a_deleted_one_back() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    let post = id();
    edit(&laptop, &post, "", "One").await;
    edit(&laptop, &post, "One", "One two").await;

    let (error, row) = phone.push(delete(&post, &[segment(&post, "One")])).await;
    assert!(error.as_str().unwrap().contains("not deleted"), "{error}");
    assert_eq!(texts(&row).0, ["One two"]);

    let (error, row) = laptop
        .push(delete(&post, &[segment(&post, "One two")]))
        .await;
    assert_eq!(error, Value::Null);
    assert!(row["data"]["deleted_at"].is_i64());

    let row = edit(&phone, &post, "One", "Once").await;
    assert_eq!(row["data"]["deleted_at"], Value::Null);
    assert_eq!(texts(&row), (vec!["Once two"], vec![]));
}

#[tokio::test]
async fn a_post_with_an_unseen_image_or_copy_is_not_deleted() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let (post, image) = (id(), id());
    let one = segment(&post, "One");
    upload_png(&browser, &image).await;
    edit(&browser, &post, "", "One").await;

    let mut with_image = one.clone();
    with_image["media_ids"] = json!([image]);
    browser
        .push(save(&post, from_ref(&one), from_ref(&with_image)))
        .await;
    let (error, _) = browser.push(delete(&post, &[one])).await;
    assert!(error.as_str().unwrap().contains("not deleted"), "{error}");

    let row = edit(&browser, &post, "", "Two").await;
    let mut deletion = delete(&post, &[with_image]);
    let (error, _) = browser.push(deletion.clone()).await;
    assert!(error.as_str().unwrap().contains("not deleted"), "{error}");
    deletion["id"] = id().into();
    deletion["copies"] = json!([row["data"]["copies"][0]["id"]]);
    let (error, row) = browser.push(deletion).await;
    assert_eq!(error, Value::Null);
    assert!(row["data"]["deleted_at"].is_i64());
}

#[tokio::test]
async fn undoing_a_deletion_needs_no_edit() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let post = id();
    edit(&browser, &post, "", "One").await;
    browser.push(delete(&post, &[segment(&post, "One")])).await;
    let row = edit(&browser, &post, "One", "One").await;
    assert_eq!(row["data"]["deleted_at"], Value::Null);
}

#[tokio::test]
async fn a_refused_change_does_not_stop_the_others() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let (post, first) = (id(), id());
    let too_long = "x".repeat(500_001);
    let answer = browser
        .push_all(&[
            save(&post, &[], &[segment(&first, "One")]),
            save(
                &post,
                &[],
                &[segment(&first, &too_long), segment(&id(), &too_long)],
            ),
            with_id(json!({ "type": "publish_to_the_moon", "post": post })),
            with_id(json!({ "type": "save_post", "post": "../../piggy.db" })),
            save(&post, &[], &[segment(&first, "One"), segment(&first, "1")]),
            save(&post, &[segment(&first, "One")], &[segment(&first, "Two")]),
        ])
        .await;
    let errors: Vec<_> = answer["results"].as_array().unwrap().iter().collect();
    assert_eq!(errors[0]["error"], Value::Null);
    assert!(errors[1]["error"].as_str().unwrap().contains("1000000"));
    assert!(errors[2]["error"].as_str().unwrap().contains("Update"));
    assert!(errors[3]["error"].as_str().unwrap().contains("Update"));
    assert!(errors[4]["error"].as_str().unwrap().contains("twice"));
    assert_eq!(errors[5]["error"], Value::Null);
    assert_eq!(texts(&answer["rows"][0]), (vec!["Two"], vec![]));
}

/// Outboxes keep changes in this form for as long as a browser is offline. If this test fails, fix the
/// code and not the test.
#[tokio::test]
async fn changes_written_by_older_versions_are_understood() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let image = "0198c5a0-0000-7000-8000-00000000000a";
    upload_png(&browser, image).await;
    let version_1 = json!([
        {
            "id": "0198c5a0-0000-7000-8000-000000000001",
            "type": "save_post",
            "post": "0198c5a0-0000-7000-8000-00000000000b",
            "base": [],
            "segments": [{
                "id": "0198c5a0-0000-7000-8000-00000000000c",
                "text": "One",
                "media_ids": [image],
            }],
            "alt_texts": {},
            "add_copies": [],
            "drop_copies": [],
        },
        {
            "id": "0198c5a0-0000-7000-8000-000000000002",
            "type": "save_alt_text",
            "media": image,
            "post": "0198c5a0-0000-7000-8000-00000000000b",
            "base": "",
            "text": "A pig",
        },
        {
            "id": "0198c5a0-0000-7000-8000-000000000003",
            "type": "delete_post",
            "post": "0198c5a0-0000-7000-8000-00000000000b",
            "segments": [{
                "id": "0198c5a0-0000-7000-8000-00000000000c",
                "text": "One",
                "media_ids": [image],
            }],
            "alt_texts": { image: "A pig" },
            "copies": [],
        },
        {
            "id": "0198c5a0-0000-7000-8000-000000000004",
            "type": "delete_post",
            "post": "0198c5a0-0000-7000-8000-00000000000b",
            "segments": [],
        },
    ]);
    let answer = browser.push_all(version_1.as_array().unwrap()).await;
    for result in answer["results"].as_array().unwrap() {
        assert_eq!(result["error"], Value::Null);
    }
    let [post, media] = answer["rows"].as_array().unwrap().as_slice() else {
        panic!("{answer}");
    };
    assert_eq!(post["data"]["segments"][0]["media_ids"], json!([image]));
    assert!(post["data"]["deleted_at"].is_i64());
    assert_eq!(media["data"]["alt_text"], "A pig");
}

#[tokio::test]
async fn alt_texts_are_merged_too() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let (post, image) = (id(), id());
    upload_png(&browser, &image).await;
    edit(&browser, &post, "", "Look").await;
    let alt = |base: &str, text: &str| {
        with_id(json!({
            "type": "save_alt_text", "media": image, "post": post, "base": base, "text": text,
        }))
    };
    browser.push(alt("", "A pig")).await;
    let (_, row) = browser.push(alt("A pig", "A boar")).await;
    assert_eq!(row["data"]["alt_text"], "A boar");

    let answer = browser.push_all(&[alt("A pig", "A cow")]).await;
    assert_eq!(answer["rows"][0]["data"]["alt_text"], "A boar");
    assert_eq!(texts(&answer["rows"][1]), (vec!["Look"], vec!["A cow"]));
    assert_eq!(answer["rows"][1]["data"]["copies"][0]["of"], *image);
}

#[tokio::test]
async fn an_image_with_an_unseen_alt_text_is_not_removed() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let (post, image) = (id(), id());
    let first = segment(&post, "Look");
    let mut second = segment(&id(), "And");
    second["media_ids"] = json!([image]);
    let both = [first.clone(), second.clone()];
    upload_png(&browser, &image).await;
    browser.push(save(&post, &[], &both)).await;
    let alt = json!({
        "type": "save_alt_text", "media": image, "post": post, "base": "", "text": "A pig",
    });
    browser.push(with_id(alt)).await;

    second["media_ids"] = json!([]);
    let without_image = [first.clone(), second];
    let with_alt_text = |mut change: Value, text: &str| {
        change["alt_texts"] = json!({ image.clone(): text });
        change
    };
    for smaller in [&without_image[..], from_ref(&first)] {
        let removal = with_alt_text(save(&post, &both, smaller), "");
        let (error, row) = browser.push(removal).await;
        assert_eq!(error, Value::Null);
        assert_eq!(row["data"]["segments"], json!(both));
    }
    let deletion = with_alt_text(delete(&post, &both), "A cow");
    let (error, _) = browser.push(deletion).await;
    assert!(error.as_str().unwrap().contains("not deleted"), "{error}");

    let deletion = with_alt_text(delete(&post, &both), "A pig");
    let (error, _) = browser.push(deletion).await;
    assert_eq!(error, Value::Null);
    let removal = with_alt_text(save(&post, &both, &without_image), "A pig");
    let (_, row) = browser.push(removal).await;
    assert_eq!(row["data"]["segments"], json!(without_image));
}

#[tokio::test]
async fn a_browser_can_bring_back_the_copies_that_a_server_lost() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let post = id();
    let copy = |text: &str| json!({ "id": id(), "of": post, "text": text });
    let copies = [copy("Good night"), copy("Good morning")];
    let restore = |copies: &[Value]| {
        let mut change = save(&post, &[], &[segment(&post, "Good day")]);
        change["add_copies"] = json!(copies);
        change
    };
    browser.push(restore(&copies[..1])).await;
    let (_, row) = browser.push(restore(&copies)).await;
    assert_eq!(row["data"]["copies"], json!(copies));

    // The user discarded one of them before the change was sent.
    let mut change = restore(&copies);
    change["drop_copies"] = json!([copies[0]["id"]]);
    let (_, row) = browser.push(change).await;
    assert_eq!(row["data"]["copies"], json!(copies[1..]));

    // The copy that won before is the text of the backup.
    let mut change = save(&post, &[], &[segment(&post, "Good evening")]);
    change["add_copies"] = json!([copy("Good day")]);
    let (_, row) = browser.push(change).await;
    assert_eq!(
        texts(&row),
        (vec!["Good day"], vec!["Good morning", "Good evening"])
    );
}

#[tokio::test]
async fn an_alt_text_brings_a_deleted_post_back_and_is_refused_without_its_image() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let (post, image) = (id(), id());
    let without_image = [segment(&post, "Look")];
    let mut with_image = without_image.clone();
    with_image[0]["media_ids"] = json!([image]);
    let alt = |base: &str, text: &str| {
        with_id(json!({
            "type": "save_alt_text", "media": image, "post": post, "base": base, "text": text,
        }))
    };
    upload_png(&browser, &image).await;
    browser.push(save(&post, &[], &with_image)).await;
    browser.push(delete(&post, &with_image)).await;

    let deleted = browser.push_all(&[alt("", "")]).await;
    assert!(deleted["rows"][1]["data"]["deleted_at"].is_i64());
    let edited = browser.push_all(&[alt("", "A pig")]).await;
    assert_eq!(edited["rows"][1]["data"]["deleted_at"], Value::Null);

    let mut removal = save(&post, &with_image, &without_image);
    removal["alt_texts"] = json!({ image.clone(): "A pig" });
    browser.push(removal).await;
    let (error, row) = browser.push(alt("A pig", "A boar")).await;
    assert!(error.as_str().unwrap().contains("removed"), "{error}");
    assert_eq!(row["data"]["alt_text"], "A pig");
}

#[tokio::test]
async fn a_merge_never_makes_a_post_that_cannot_be_edited() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let post = id();
    let threads: Vec<Vec<Value>> = (0..2)
        .map(|_| (0..600).map(|_| segment(&id(), "")).collect())
        .collect();
    browser.push(save(&post, &[], &threads[0])).await;
    let (error, row) = browser.push(save(&post, &[], &threads[1])).await;
    assert!(error.as_str().unwrap().contains("1000 posts"), "{error}");
    assert_eq!(row["data"]["segments"], json!(threads[0]));
}

#[tokio::test]
async fn the_longest_post_can_be_edited() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let post = id();
    // Characters of four bytes.
    let text = "🐷".repeat(1_000_000);
    let edited = text.replacen('🐷', "🐽", 1);
    edit(&browser, &post, "", &text).await;
    assert_eq!(
        texts(&edit(&browser, &post, &text, &edited).await).0,
        [edited]
    );

    let body = Body::from(vec![b' '; 10_000_001]);
    let response = browser.send(Method::POST, "/api/sync/push", body).await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn pulls_come_in_pages_and_show_only_the_latest_state() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let posts: Vec<String> = (0..150).map(|_| id()).collect();
    let mut mutations: Vec<Value> = posts
        .iter()
        .map(|post| save(post, &[], &[segment(post, "One")]))
        .collect();
    mutations.push(save(
        &posts[0],
        &[segment(&posts[0], "One")],
        &[segment(&posts[0], "Two")],
    ));
    browser.push_all(&mutations).await;

    let (first, seq) = browser.pull(0, false).await;
    assert_eq!((first.len(), seq), (100, 101));
    let (second, seq) = browser.pull(seq, false).await;
    assert_eq!((second.len(), seq), (50, 151));
    assert_eq!(texts(&second[49]).0, ["Two"]);
    // A browser that has more than the server learns it from the lower number.
    assert_eq!(browser.pull(900, true).await, (vec![], 151));
    assert_eq!(server.sql("SELECT synced_seq FROM session").await, 0);
}

#[tokio::test]
async fn an_expired_session_keeps_the_change_for_the_next_sign_in() {
    let server = Server::new();
    let mut browser = Browser::first(&server).await;
    let post = id();
    let body = json!({ "mutations": [save(&post, &[], &[segment(&post, "One")])] }).to_string();
    server
        .sql("UPDATE session SET expires_at = unixepoch() RETURNING 1")
        .await;
    for (method, path) in [
        (Method::POST, "/api/sync/push"),
        (Method::GET, "/api/sync/pull?since=0"),
        (Method::GET, "/api/sync/events"),
        (Method::GET, &format!("/api/media/{post}")),
        (Method::PUT, &format!("/api/media/{post}")),
    ] {
        let response = browser.send(method, path, body.clone()).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(error(response).await, "You are signed out.");
    }
    assert_eq!(server.sql("SELECT count(*) FROM post").await, 0);

    browser.cookie = cookie(&server.sign_in(PASSWORD).await);
    let response = browser.send(Method::POST, "/api/sync/push", body).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(server.sql("SELECT count(*) FROM post").await, 1);
}

#[tokio::test]
async fn events_tell_the_latest_seq_at_once_and_after_changes() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    let post = id();
    edit(&laptop, &post, "", "One").await;

    // Like after a reconnect: the change happened before.
    let response = phone
        .send(Method::GET, "/api/sync/events", Body::empty())
        .await;
    assert_eq!(
        header_value(&response, header::CONTENT_TYPE),
        "text/event-stream"
    );
    let mut events = response.into_body().into_data_stream();
    assert_eq!(events.next().await.unwrap().unwrap(), "data: 1\n\n");
    edit(&laptop, &post, "One", "Two").await;
    assert_eq!(events.next().await.unwrap().unwrap(), "data: 2\n\n");

    // Nothing changed, so nobody has to wake up.
    edit(&laptop, &post, "Two", "Two").await;
    let quiet = tokio::time::timeout(Duration::from_millis(50), events.next()).await;
    assert!(quiet.is_err());
}

#[tokio::test]
async fn a_request_that_was_given_up_still_wakes_the_browsers() {
    let server = Server::new();
    let mut latest_seq = server.app.latest_seq.subscribe();
    let (post, first) = (id(), id());
    let mutation = serde_json::from_value(save(&post, &[], &[segment(&first, "Hi")])).unwrap();
    let mut push = Box::pin(apply(&server.app, vec![mutation], None));
    // Starts it. Then the connection breaks.
    let _ = push.as_mut().now_or_never();
    drop(push);

    let changed = tokio::time::timeout(Duration::from_secs(5), latest_seq.changed());
    changed.await.expect("the browsers wake up").unwrap();
    assert_eq!(*latest_seq.borrow(), Some(1));
}

#[tokio::test]
async fn deleted_posts_go_when_every_browser_knows_and_mutations_stay() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    let post = id();
    edit(&laptop, &post, "", "One").await;
    phone.catch_up().await;
    laptop.push(delete(&post, &[segment(&post, "One")])).await;
    laptop.catch_up().await;
    server
        .sql("UPDATE post SET deleted_at = deleted_at - 31 * 86400 RETURNING 1")
        .await;

    // The phone may still have an edit that brings the post back.
    server.clean_up().await;
    assert_eq!(server.sql("SELECT count(*) FROM post").await, 1);

    phone.catch_up().await;
    server.clean_up().await;
    assert_eq!(server.sql("SELECT count(*) FROM post").await, 0);
    assert_eq!(server.sql("SELECT count(*) FROM mutation").await, 2);
    let (rows, _) = laptop.pull(2, false).await;
    assert_eq!(rows[0]["id"], *post);
    assert_eq!(rows[0]["data"], Value::Null);
}
