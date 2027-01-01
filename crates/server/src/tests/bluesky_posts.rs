//! Accounts on Bluesky, and the posts that Piggy publishes on them. It is a fake one here.

use std::io::Cursor;

use image::{ImageFormat, Rgb, RgbImage};
use tokio::{sync::oneshot, time};

use super::{
    backups::sent,
    bluesky::{BAKERY, NEW_PASSWORD, OTHER_PASSWORD, PASSWORD, REPLIES, TOKEN},
    connections::capture_log,
    direct::{NOWHERE, Setup},
    fake::{Fake, Reaction, works},
    media::{MP4, upload},
    publishing::{later, publish},
    sync::{Browser, id, save, segment, with_id},
    *,
};
use crate::{auth::lock, time::unix_now};

const HANDLE: &str = "bakery.bsky.social";
const RESOLVE: &str = "GET /xrpc/com.atproto.identity.resolveHandle";
const DOCUMENT: &str = "GET /did:plc:bakery";
const LOG_IN: &str = "POST /xrpc/com.atproto.server.createSession";
const REFRESH: &str = "POST /xrpc/com.atproto.server.refreshSession";
const ME: &str = "GET /xrpc/com.atproto.server.getSession";
const RECORD: &str = "GET /xrpc/com.atproto.repo.getRecord";
/// Whether there is a choice of who can reply.
const RULE: &str = "GET app.bsky.feed.threadgate";
const UPLOAD: &str = "POST /xrpc/com.atproto.repo.uploadBlob";
const STATUS: &str = "GET /xrpc/app.bsky.video.getJobStatus";
const POST: &str = "POST /xrpc/com.atproto.repo.applyWrites";
const NOT_THERE: &str =
    "The post is not on Bluesky, so it was not published. You can publish it again.";
const HAD_ARRIVED: &str =
    "The post had arrived at Bluesky the first time, so it was not sent again.";
const OTHER_VERSION: &str = "Bluesky has another version of this post, and takes only one. If you want this one instead, delete the other one there first, with all posts of its thread. Then say here what you found.";
const IS_OTHER_VERSION: &str =
    "Another version of this post is online, and not the one that you see here.";
/// An image of 3 by 2 pixels, and what a program wrote into it.
pub const NOTE: &[u8] = b"\0\0\0\x0CtEXtPlace\0Bakery\0\0\0\0";
pub const IMAGE_START: &[u8] =
    b"\x89PNG\r\n\x1A\n\0\0\0\x0DIHDR\0\0\0\x03\0\0\0\x02\x08\x02\0\0\0\0\0\0\0";
pub const IMAGE_END: &[u8] = b"\0\0\0\0IEND\0\0\0\0";
/// The camera was turned to the side. It is the same in all types of images.
pub const TURNED: &[u8] = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";

fn problem() -> Reaction {
    Reaction::Answer(503, &[], json!({}))
}

fn could_not_look(delivery: &Value) -> bool {
    let error = delivery["error"].as_str().unwrap_or_default();
    error.contains("could not look for it")
}

fn image() -> Vec<u8> {
    [IMAGE_START, NOTE, IMAGE_END].concat()
}

/// The key of a record, which is the last part of its address.
fn key(address: &str) -> &str {
    address.rsplit('/').next().unwrap()
}

impl Browser<'_> {
    async fn add_bluesky(&self, handle: &str, password: &str) -> Response<Body> {
        let body = json!({ "network": "bluesky", "handle": handle, "password": password });
        self.send(Method::POST, "/api/accounts", body.to_string())
            .await
    }

    /// Connects an account of the fake Bluesky, and returns the id of its channel.
    async fn connect_bluesky(&self, fake: &Fake, handle: &str, password: &str) -> String {
        let mut response = self.add_bluesky(handle, password).await;
        assert_eq!(response.status(), StatusCode::OK);
        let account = json_body(&mut response).await;
        fake.take();
        account["channel"].as_str().unwrap().to_owned()
    }
}

impl Setup {
    pub async fn bluesky() -> Self {
        let connect = async |browser: &Browser<'_>, fake: &Fake| {
            browser.connect_bluesky(fake, HANDLE, PASSWORD).await
        };
        Self::connect(|_| (), connect).await
    }

    fn posts(&self) -> Vec<Value> {
        let service = self.fake.service();
        service.bluesky.posts().into_iter().cloned().collect()
    }

    fn out(&self) -> Vec<String> {
        let service = self.fake.service();
        let texts = service.bluesky.texts().into_iter();
        texts.map(str::to_owned).collect()
    }

    /// Lets a request that publishes something arrive after all. Returns whether Bluesky takes it.
    fn arrive(&self, index: usize) -> bool {
        let mut service = self.fake.service();
        let mut requests = service.requests.iter().filter(|r| r.name == POST);
        let request = requests.nth(index).unwrap().json.clone();
        service.bluesky.write(BAKERY, &request).status() == StatusCode::OK
    }

    /// Deletes posts like the app of Bluesky does it, which leaves who can reply to them.
    fn delete(&self, texts: &[&str]) {
        let is_left = |record: &Value| !texts.iter().any(|text| record["text"] == *text);
        let mut service = self.fake.service();
        let records = &mut service.bluesky.records;
        records.retain(|_, record| is_left(record));
    }

    /// Who can reply, for each thread where not everyone can.
    fn rules(&self) -> Vec<Value> {
        let service = self.fake.service();
        let records = service.bluesky.records.iter();
        let rules = records.filter(|(address, _)| address.contains(REPLIES));
        rules.map(|(_, rule)| rule["allow"].clone()).collect()
    }

    /// Publishes two versions of a post, and the first one only arrives when Piggy sends the second one. `next` is what
    /// happens when Piggy looks for them a second time. Returns the id of the post.
    async fn publish_two(&self, old: &[&str], new: &[&str], next: Reaction) -> String {
        let post = self.browser().draft("", &[&self.channel]).await;
        self.fake.next(POST, problem());
        let draft = [segment(&post, "")];
        let before = self.publish_version(&post, &draft, old, json!({})).await;
        assert_eq!(self.error(&post, "failed").await, NOT_THERE);
        let (go_on, ready) = oneshot::channel();
        self.fake.next(POST, Reaction::Wait(ready));
        self.publish_version(&post, &before, new, json!({})).await;
        self.wait(&post, "submitting").await;
        assert!(self.arrive(0));
        self.fake.next(RECORD, works());
        self.fake.next(RECORD, next);
        go_on.send(None).unwrap();
        self.wait(&post, "unknown").await;
        post
    }

    /// Lets the next look find nothing, whatever is there.
    fn hide_next(&self) {
        let missing = json!({ "error": "RecordNotFound" });
        self.fake.next(RECORD, Reaction::Answer(400, &[], missing));
    }

    /// The keys of the records in each request that publishes something.
    fn attempts(&self) -> Vec<Vec<String>> {
        let service = self.fake.service();
        let requests = service.requests.iter().filter(|r| r.name == POST);
        let keys = requests.map(|request| {
            let writes = request.json["writes"].as_array().unwrap().iter();
            writes
                .map(|write| write["rkey"].as_str().unwrap().to_owned())
                .collect()
        });
        keys.collect()
    }
}

#[tokio::test]
async fn an_account_on_bluesky_becomes_a_channel() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    // The app puts invisible characters around a handle.
    let handle = " \u{202A}@Bakery.bsky.social\u{202C} ";
    let password = format!(" {PASSWORD}\n");
    let mut response = browser.add_bluesky(handle, &password).await;
    assert_eq!(response.status(), StatusCode::OK);
    let account = json_body(&mut response).await;
    assert_eq!(fake.take(), [RESOLVE, DOCUMENT, LOG_IN, ME, RECORD]);
    let channel = account["channel"].as_str().unwrap();
    assert_eq!(
        account,
        json!({
            "channel": channel, "network": "bluesky", "handle": HANDLE,
            "checked_at": account["checked_at"], "error": null,
        })
    );
    assert_eq!(
        browser.channel_data(channel).await,
        json!({
            "service": "direct", "platform": "bluesky", "name": "The Bakery", "handle": HANDLE,
            "kind": null, "state": "ready", "note": null, "text_limit": null, "reminders": "never",
            "default_reminder": false, "slots": null, "boards": null, "schema": null, "tools": [],
            "defaults": {},
        })
    );

    // It has another handle since, and it is the same account.
    fake.service().bluesky.handles[0].0 = "bread.example.com";
    let mut refreshed = browser.refresh_account(channel).await;
    assert_eq!(json_body(&mut refreshed).await["error"], Value::Null);
    let data = browser.channel_data(channel).await;
    assert_eq!(data["handle"], "bread.example.com");
    assert_eq!(browser.accounts().await[0]["handle"], "bread.example.com");
    // The session still works, so there is no other login.
    assert_eq!(fake.take(), [ME, RECORD]);
    let again = browser
        .connect_bluesky(&fake, "bread.example.com", NEW_PASSWORD)
        .await;
    assert_eq!(again, channel);
    // It has no other name.
    let cafe = browser
        .connect_bluesky(&fake, "cafe.example.com", OTHER_PASSWORD)
        .await;
    assert_eq!(
        browser.channel_data(&cafe).await["name"],
        "cafe.example.com"
    );
}

#[tokio::test]
async fn a_login_on_bluesky_that_does_not_work_is_not_stored() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    let no_handle = "Enter your handle on Bluesky, such as name.bsky.social. Your email address does not work here.";
    let no_app_password = "This is not an app password. Create one in the settings of Bluesky, and never enter the password of your account here. An app password looks like abcd-efgh-ijkl-mnop.";
    for (handle, password, problem) in [
        ("", PASSWORD, no_handle),
        ("me@example.com", PASSWORD, no_handle),
        (HANDLE, "", no_app_password),
        (HANDLE, "the password of the account", no_app_password),
    ] {
        let response = browser.add_bluesky(handle, password).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error(response).await, problem);
    }
    // Nobody saw any of that.
    assert_eq!(fake.take(), [""; 0]);

    assert_eq!(
        error(browser.add_bluesky("nobody.bsky.social", PASSWORD).await).await,
        "There is no account with the handle nobody.bsky.social on Bluesky."
    );
    assert_eq!(
        error(browser.add_bluesky(HANDLE, OTHER_PASSWORD).await).await,
        "Bluesky does not accept this app password for bakery.bsky.social. Create a new one there, and copy it."
    );
    fake.service().bluesky.status = Some("suspended");
    assert_eq!(
        error(browser.add_bluesky(HANDLE, PASSWORD).await).await,
        "This account is not active on Bluesky (suspended), so nothing can be published on it."
    );
    fake.take();
    // Everybody on the way could read the app password.
    for home in [
        "http://example.com",
        "ftp://example.com",
        "https://me:secret@example.com",
        "",
    ] {
        fake.service().bluesky.home = Some(home.into());
        assert_eq!(
            error(browser.add_bluesky(HANDLE, PASSWORD).await).await,
            "Bluesky does not say on which server this account is.",
            "{home}"
        );
        assert_eq!(fake.count(LOG_IN), 0);
    }
    assert_eq!(browser.accounts().await, json!([]));
    assert_eq!(browser.rows("channel").await, []);
}

#[tokio::test]
async fn a_post_on_bluesky_has_links_images_and_settings() {
    let setup = Setup::bluesky().await;
    let (browser, fake, channel) = (setup.browser(), &setup.fake, &setup.channel);
    let photo = id();
    let stored = upload(&browser, &photo, image()).await;
    assert_eq!(stored.status(), StatusCode::OK);
    let (post, mut request) = browser.draft_with(&photo, " A loaf ", &[channel]).await;
    let text = "Größe: https://example.com/bread @cafe.example.com @nobody.example.com #Brot";
    let settings = json!({ "replies": "nobody", "content_warning": "graphic_media" });
    let media = json!({ "id": post, "text": "Look", "media_ids": [photo] });
    let with_text = json!({ "id": post, "text": text, "media_ids": [photo] });
    browser.push(save(&post, &[media], &[with_text])).await;
    let choice =
        json!({ "type": "save_settings", "post": post, "channel": channel, "settings": settings });
    browser.push(with_id(choice)).await;
    request["deliveries"][0]["segments"][0]["text"] = text.into();
    request["deliveries"][0]["settings"] = settings;
    assert_eq!(browser.push(request).await.0, Value::Null);
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    let address = delivery["remote_id"].as_str().unwrap();
    let start = format!("at://{BAKERY}/app.bsky.feed.post/");
    assert_eq!(address, format!("{start}{}", key(address)));
    assert_eq!(
        delivery["url"],
        format!("https://bsky.app/profile/{BAKERY}/post/{}", key(address))
    );
    assert!((unix_now() - delivery["published_at"].as_i64().unwrap()).abs() < 5);
    assert_eq!(fake.take(), [ME, UPLOAD, RESOLVE, RESOLVE, ME, RULE, POST]);

    let service = fake.service();
    let records = &service.bluesky.records;
    let record = &records[address];
    let place =
        |start: usize, part: &str| json!({ "byteStart": start, "byteEnd": start + part.len() });
    let shown = record["text"].as_str().unwrap();
    // One word starts later in bytes than in letters.
    let at = |part: &str| place(shown.find(part).unwrap(), part);
    assert_eq!(
        *record,
        json!({
            "$type": "app.bsky.feed.post", "createdAt": record["createdAt"],
            "text": "Größe: example.com/bread @cafe.example.com @nobody.example.com #Brot",
            "facets": [
                {
                    "index": at("example.com/bread"),
                    "features": [{
                        "$type": "app.bsky.richtext.facet#link", "uri": "https://example.com/bread",
                    }],
                },
                {
                    "index": at("@cafe.example.com"),
                    "features": [{ "$type": "app.bsky.richtext.facet#mention", "did": "did:plc:cafe" }],
                },
                {
                    "index": at("#Brot"),
                    "features": [{ "$type": "app.bsky.richtext.facet#tag", "tag": "Brot" }],
                },
            ],
            "embed": {
                "$type": "app.bsky.embed.images",
                "images": [{
                    "alt": "A loaf", "aspectRatio": { "width": 3, "height": 2 },
                    "image": {
                        "$type": "blob", "ref": { "$link": "bafkreia" }, "mimeType": "image/png",
                        "size": image().len() - NOTE.len(),
                    },
                }],
            },
            "labels": {
                "$type": "com.atproto.label.defs#selfLabels", "values": [{ "val": "graphic-media" }],
            },
        })
    );
    let (mime, bytes) = &service.bluesky.files["bafkreia"];
    assert_eq!(mime, "image/png");
    assert_eq!(*bytes, [IMAGE_START, IMAGE_END].concat());
    // Who can reply is another record with the same key.
    let gate = &records[&format!("at://{BAKERY}/app.bsky.feed.threadgate/{}", key(address))];
    assert_eq!(
        *gate,
        json!({
            "$type": "app.bsky.feed.threadgate", "post": address, "allow": [],
            "createdAt": gate["createdAt"],
        })
    );
}

#[tokio::test]
async fn an_account_that_is_mentioned_often_is_looked_up_once() {
    let setup = Setup::bluesky().await;
    let both = "@cafe.example.com and @nobody.example.com";
    let post = setup.publish_thread(&[both, both]).await;
    assert_eq!(setup.error(&post, "published").await, Value::Null);
    assert_eq!(setup.fake.take(), [RESOLVE, RESOLVE, ME, RULE, POST]);
    let mentions = |post: &Value| post["facets"].as_array().unwrap().len();
    assert!(setup.posts().iter().all(|post| mentions(post) == 1));
}

#[tokio::test]
async fn a_photo_is_upright_and_small_enough_for_bluesky() {
    let setup = Setup::bluesky().await;
    let browser = setup.browser();
    let bytes_of = |image: RgbImage, format| {
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    };
    let mut turned = bytes_of(RgbImage::new(48, 32), ImageFormat::Jpeg);
    turned.splice(2..2, [b"\xFF\xE1\0\x22Exif\0\0", TURNED].concat());
    // Nobody can pack it better, because no pixel is like the one before.
    let mut number = 1_u32;
    let large = RgbImage::from_fn(900, 800, |_, _| {
        number = number.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        Rgb([0, 1, 2].map(|index| number.to_be_bytes()[index]))
    });
    let large = bytes_of(large, ImageFormat::Png);
    assert!(large.len() > 2_000_000);
    for (file, width, height) in [(turned, 32, 48), (large, 900, 800)] {
        let photo = id();
        upload(&browser, &photo, file.clone()).await;
        let (post, request) = browser.draft_with(&photo, "", &[&setup.channel]).await;
        browser.push(request).await;
        assert_eq!(setup.error(&post, "published").await, Value::Null);
        let sent = setup.posts().pop().unwrap()["embed"]["images"][0].clone();
        assert_eq!(
            sent["aspectRatio"],
            json!({ "width": width, "height": height })
        );
        assert_eq!(sent["image"]["mimeType"], "image/jpeg");
        let service = setup.fake.service();
        let hash = sent["image"]["ref"]["$link"].as_str().unwrap();
        let (mime, bytes) = &service.bluesky.files[hash];
        assert_eq!(mime, "image/jpeg");
        assert!(bytes.len() <= 2_000_000);
        let size = imagesize::blob_size(bytes).unwrap();
        assert_eq!((size.width, size.height), (width, height));
        // The other networks still get what the user has added.
        let original = std::fs::read(setup.server.media_dir().join(&photo)).unwrap();
        assert!(original == file);
    }
}

#[tokio::test]
async fn an_image_that_bluesky_cannot_get_stays_here() {
    let setup = Setup::bluesky().await;
    let browser = setup.browser();
    let chunk = |kind: &[u8], content: &[u8]| {
        let length = (content.len() as u32).to_be_bytes();
        [&length[..], kind, content, &[0; 4]].concat()
    };
    let animation = [
        IMAGE_START,
        &chunk(b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]),
        &chunk(b"IDAT", &[0; 2_000_000]),
        IMAGE_END,
    ];
    // 8,000 by 8,000 pixels with 16 bits for each color.
    let deep = [
        &IMAGE_START[..8],
        b"\0\0\0\x0DIHDR\0\0\x1F\x40\0\0\x1F\x40\x10\x02\0\0\0\xD9\x03\xE6\xE0",
        &chunk(b"eXIf", TURNED),
        &chunk(b"IDAT", b""),
        IMAGE_END,
    ];
    for (file, reason) in [
        (
            IMAGE_START.to_vec(),
            "Piggy cannot read an image of this post, so it cannot take out what the image says about you, such as a place. Save the image again as a JPEG or PNG file, and replace it.",
        ),
        (
            animation.concat(),
            "An animated image of this post is too large. Bluesky takes up to 2 MB, and Piggy would make a still picture of it. Make it smaller yourself, and replace it.",
        ),
        (
            deep.concat(),
            "An image of this post has too many pixels for Piggy to get it ready for Bluesky. Save it with fewer pixels, and replace it.",
        ),
    ] {
        let photo = id();
        upload(&browser, &photo, file).await;
        let (post, request) = browser.draft_with(&photo, "", &[&setup.channel]).await;
        browser.push(request).await;
        assert_eq!(setup.error(&post, "failed").await, reason);
    }
    assert_eq!(setup.fake.count(UPLOAD) + setup.fake.count(POST), 0);
}

#[tokio::test]
async fn an_upload_ends_when_nobody_wants_the_post_any_more() {
    let setup = Setup::bluesky().await;
    let (browser, video) = (setup.browser(), id());
    upload(&browser, &video, MP4).await;
    let (post, request) = browser.draft_with(&video, "", &[&setup.channel]).await;
    setup.fake.service().bluesky.processing = 1;
    setup.fake.next(STATUS, Reaction::Silent);
    browser.push(request).await;
    setup.fake.until(STATUS).await;
    time::pause();
    time::advance(Duration::from_secs(60 * 60)).await;
    time::resume();
    assert_eq!(
        setup.error(&post, "failed").await,
        "You wanted to publish this a while ago, but Piggy could not do it then. Publish it again if you still want to."
    );
    assert_eq!(setup.out(), [""; 0]);
}

#[tokio::test]
async fn a_video_goes_through_the_video_service() {
    const VIDEO: &str = "POST /xrpc/app.bsky.video.uploadVideo";
    let setup = Setup::bluesky().await;
    let (browser, fake, channel) = (setup.browser(), &setup.fake, &setup.channel);
    let video = id();
    // A phone says where it was, at the end of the file.
    let file = |note: &[u8]| [&MP4[..24], b"\0\0\0\x18moov\0\0\0\x10", note].concat();
    upload(&browser, &video, file(b"udta+48.1351")).await;
    fake.service().bluesky.processing = 2;
    let (post, request) = browser.draft_with(&video, "Baking", &[channel]).await;
    // Another upload would take longer than another question.
    fake.next(STATUS, problem());
    browser.push(request).await;
    setup.wait(&post, "published").await;
    let access = "GET /xrpc/com.atproto.server.getServiceAuth";
    assert_eq!(
        fake.take(),
        [ME, access, VIDEO, STATUS, STATUS, STATUS, ME, RULE, POST]
    );
    let hash = json!({ "$link": "bafkreia" });
    assert_eq!(
        setup.posts()[0]["embed"],
        json!({
            "$type": "app.bsky.embed.video", "alt": "Baking",
            "video": { "$type": "blob", "ref": hash, "mimeType": "video/mp4", "size": file(&[0; 12]).len() },
        })
    );
    let sent = setup.fake.service().bluesky.files["bafkreia"].1.clone();
    assert_eq!(sent, file(b"free\0\0\0\0\0\0\0\0"));

    // The service knows the video already, and says so with an error.
    let blob = setup.posts()[0]["embed"]["video"].clone();
    let known = json!({ "error": "already_exists", "jobId": "job-1", "blob": blob });
    fake.next(VIDEO, Reaction::Answer(409, &[], known));
    let (post, request) = browser.draft_with(&video, "Baking", &[channel]).await;
    browser.push(request).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.out().len(), 2);

    let job = json!({
        "jobId": "job-1", "state": "JOB_STATE_FAILED", "error": "failed", "message": "It is too long",
    });
    for (reaction, message) in [
        (
            Reaction::Answer(200, &[], json!({ "jobStatus": job })),
            "Bluesky could not convert a video of this post: It is too long",
        ),
        // This says nothing about the login.
        (
            Reaction::Answer(401, &[], json!({ "error": "unconfirmed_email" })),
            "Bluesky does not take a video from this account. Confirm the email address of the account in the settings of Bluesky, and try again.",
        ),
    ] {
        fake.next(VIDEO, reaction);
        let (post, request) = browser.draft_with(&video, "Baking", &[channel]).await;
        browser.push(request).await;
        assert_eq!(setup.error(&post, "failed").await, message);
        assert_eq!(browser.channel_data(channel).await["state"], "ready");
    }
    assert_eq!(setup.out().len(), 2);
}

#[tokio::test]
async fn a_thread_goes_out_at_once_or_not_at_all() {
    let setup = Setup::bluesky().await;
    let error = json!({ "error": "InvalidRequest", "message": "Record is not valid" });
    setup.fake.next(POST, Reaction::Answer(400, &[], error));
    let post = setup.publish_thread(&["One", "Two", "Three"]).await;
    assert_eq!(
        setup.error(&post, "failed").await,
        "Bluesky refused this: Record is not valid"
    );
    assert_eq!(setup.out(), [""; 0]);

    let settings = json!({ "replies": "mentioned", "content_warning": "adult" });
    let post = setup.publish_with(&["One", "Two", "Three"], settings).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    let posts = setup.posts();
    let ids: Vec<&str> = delivery["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect();
    assert_eq!(delivery["remote_id"], ids[0]);
    assert_eq!(setup.out(), ["One", "Two", "Three"]);
    assert_eq!(posts[0]["reply"], Value::Null);
    let links = |index: usize| {
        let reply = &posts[index]["reply"];
        (&reply["root"]["uri"], &reply["parent"]["uri"])
    };
    assert_eq!(links(1), (&json!(ids[0]), &json!(ids[0])));
    assert_eq!(links(2), (&json!(ids[0]), &json!(ids[1])));
    // Each link has the hash of the post, too.
    assert_eq!(posts[1]["reply"]["root"], posts[2]["reply"]["root"]);
    assert_ne!(
        posts[2]["reply"]["root"]["cid"],
        posts[2]["reply"]["parent"]["cid"]
    );
    // The app shows them by time.
    let times: Vec<&str> = posts
        .iter()
        .map(|post| post["createdAt"].as_str().unwrap())
        .collect();
    assert!(times[0] < times[1] && times[1] < times[2]);
    let warning = |post: &Value| post["labels"]["values"][0]["val"] == "porn";
    assert!(posts.iter().all(warning));
    let service = setup.fake.service();
    let gates = service.bluesky.records.iter();
    let gates: Vec<_> = gates.filter(|(id, _)| id.contains("threadgate")).collect();
    assert_eq!(gates.len(), 1);
    assert_eq!(gates[0].1["post"], ids[0]);
    let rule = json!([{ "$type": "app.bsky.feed.threadgate#mentionRule" }]);
    assert_eq!(gates[0].1["allow"], rule);
}

#[tokio::test]
async fn the_limit_of_a_thread_includes_who_can_reply() {
    for (settings, limit) in [(json!({}), 200), (json!({ "replies": "nobody" }), 199)] {
        let setup = Setup::bluesky().await;
        let texts = vec!["One"; limit + 1];
        let post = setup.publish_with(&texts, settings.clone()).await;
        let delivery = setup.browser().outcome(&post, &setup.channel).await;
        assert_eq!(delivery["state"], "failed");
        assert_eq!(
            delivery["error"],
            format!(
                "This thread can have at most {limit} posts on Bluesky. Split it into shorter threads."
            )
        );
        assert_eq!(setup.fake.count(POST), 0);

        let post = setup.publish_with(&texts[..limit], settings).await;
        assert_eq!(setup.error(&post, "published").await, Value::Null);
        assert_eq!(setup.fake.count(POST), 1);
        assert_eq!(setup.out().len(), limit);
    }
}

#[tokio::test]
async fn a_thread_that_is_too_large_for_one_request_stays_here() {
    let setup = Setup::bluesky().await;
    // The text fits, but each hashtag adds its place and its name to the request.
    let tags = "#a ".repeat(100);
    let post = setup.publish_thread(&[tags.as_str(); 110]).await;
    let delivery = setup.browser().outcome(&post, &setup.channel).await;
    assert_eq!(delivery["state"], "failed");
    assert_eq!(
        delivery["error"],
        "This thread is too large to publish on Bluesky in one request. Shorten long links or split the thread."
    );
    assert_eq!(setup.fake.count(POST), 0);
}

#[tokio::test]
async fn a_session_is_renewed_and_kept() {
    let setup = Setup::bluesky().await;
    setup.fake.service().bluesky.expire();
    let post = setup.publish("Fresh bread", None).await;
    assert_eq!(setup.error(&post, "published").await, Value::Null);
    assert_eq!(setup.fake.take(), [ME, REFRESH, ME, RULE, POST]);
    assert_eq!(setup.out(), ["Fresh bread"]);

    // The old one would not work any more, so it matters that Piggy stored the new one.
    let setup = setup.crash().await.start();
    let post = setup.publish("Fresh cake", None).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.take(), [ME, RULE, POST]);

    // Nobody used it for a long time.
    setup.fake.service().bluesky.forget_sessions();
    let post = setup.publish("Fresh rolls", None).await;
    assert_eq!(setup.error(&post, "published").await, Value::Null);
    assert_eq!(
        setup.fake.take(),
        [ME, REFRESH, DOCUMENT, LOG_IN, ME, RULE, POST]
    );
}

/// The DID is always there. A handle is a domain, which can have its bad days.
#[tokio::test]
async fn an_account_works_although_its_server_does_not_know_its_handle() {
    let setup = Setup::bluesky().await;
    {
        let bluesky = &mut setup.fake.service().bluesky;
        bluesky.has_no_handles = true;
        bluesky.forget_sessions();
        bluesky.records.clear();
    }
    let browser = setup.browser();
    for is_new in [false, true] {
        if is_new {
            let again = browser
                .connect_bluesky(&setup.fake, HANDLE, NEW_PASSWORD)
                .await;
            assert_eq!(again, setup.channel);
        } else {
            let mut refreshed = browser.refresh_account(&setup.channel).await;
            assert_eq!(json_body(&mut refreshed).await["error"], Value::Null);
        }
        let channel = browser.channel_data(&setup.channel).await;
        assert_eq!(
            (&channel["handle"], &channel["name"]),
            (&json!(HANDLE), &json!(HANDLE))
        );
        assert_eq!(browser.accounts().await[0]["handle"], HANDLE);
    }
    let post = setup.publish("Fresh bread", None).await;
    assert_eq!(setup.error(&post, "published").await, Value::Null);
}

/// The old session does not come back, also if the app password is the same and the account has another handle now.
#[tokio::test]
async fn an_account_that_is_connected_again_has_the_new_session() {
    let setup = Setup::bluesky().await;
    setup.fake.service().bluesky.forget_sessions();
    setup.fake.service().bluesky.handles[0].0 = "bread.example.com";
    let me = json!({ "handle": "rolls.example.com", "active": true });
    setup.fake.next(ME, Reaction::Answer(200, &[], me));
    let browser = setup.browser();
    let again = browser
        .connect_bluesky(&setup.fake, "bread.example.com", PASSWORD)
        .await;
    assert_eq!(again, setup.channel);
    let accounts = browser.accounts().await;
    assert_eq!(accounts[0]["handle"], "rolls.example.com");
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.take(), [ME, RULE, POST]);
}

/// While somebody waits, Piggy gives up a login sooner. A post has more time.
#[tokio::test]
async fn a_check_that_gives_up_a_login_does_not_stop_the_next_posts() {
    let setup = Setup::connect(
        |options| options.login_answer_timeout = Duration::from_millis(500),
        async |browser, fake| browser.connect_bluesky(fake, HANDLE, PASSWORD).await,
    )
    .await;
    setup.fake.service().bluesky.forget_sessions();
    setup.fake.next(LOG_IN, Reaction::Silent);
    let mut checked = setup.browser().refresh_account(&setup.channel).await;
    let error = json_body(&mut checked).await["error"].take();
    assert_eq!(error, "Bluesky did not answer in time.");
    let post = setup.publish("Fresh bread", None).await;
    assert_eq!(setup.error(&post, "published").await, Value::Null);
}

/// Bluesky counts the logins, and takes only a few of them.
#[tokio::test]
async fn a_login_without_an_answer_is_not_tried_again_soon() {
    let setup = Setup::bluesky().await;
    setup.fake.service().bluesky.forget_sessions();
    setup.fake.next(LOG_IN, problem());
    let (browser, channel) = (setup.browser(), &setup.channel);
    let has_error = |delivery: &Value| delivery["error"].is_string();
    let waits = "Bluesky did not answer the last login, so Piggy waits before the next one. Piggy tries again.";
    for (text, error) in [("Fresh bread", None), ("Fresh cake", Some(waits))] {
        let start = unix_now();
        let post = setup.publish(text, None).await;
        let delivery = browser.wait_until(&post, channel, has_error).await;
        assert_eq!(delivery["state"], "pending");
        assert!(
            delivery["check_at"].as_i64().unwrap() >= start + 290,
            "{text}"
        );
        if let Some(error) = error {
            assert_eq!(delivery["error"], error);
        }
    }
    assert_eq!(setup.fake.count(LOG_IN), 1);
    // The user can still try it.
    browser
        .connect_bluesky(&setup.fake, HANDLE, NEW_PASSWORD)
        .await;
    let post = setup.publish("Fresh rolls", None).await;
    assert_eq!(setup.error(&post, "published").await, Value::Null);
}

/// A session can end between the last check and the post. Then everything before the post happens again.
#[tokio::test]
async fn a_session_that_ends_at_the_last_moment_does_not_stop_a_post() {
    for (status, name) in [
        (400, "ExpiredToken"),
        (400, "InvalidToken"),
        (401, "AuthMissing"),
    ] {
        let setup = Setup::bluesky().await;
        let over = Reaction::Answer(status, &[], json!({ "error": name }));
        setup.fake.next(POST, over);
        let post = setup.publish("Fresh bread", None).await;
        assert_eq!(setup.error(&post, "published").await, Value::Null);
        assert_eq!(setup.fake.take(), [ME, RULE, POST, ME, RULE, POST]);
        assert_eq!(setup.out(), ["Fresh bread"]);
    }
}

/// Everything that can take a while comes before the last look at the account.
#[tokio::test]
async fn an_account_that_is_removed_in_the_meantime_publishes_nothing() {
    for slow in [RESOLVE, ME, REFRESH, LOG_IN] {
        let setup = Setup::bluesky().await;
        match slow {
            REFRESH => setup.fake.service().bluesky.expire(),
            LOG_IN => setup.fake.service().bluesky.forget_sessions(),
            _ => {}
        }
        let (go_on, ready) = oneshot::channel();
        setup.fake.next(slow, Reaction::Wait(ready));
        let post = setup.publish("Hello @cafe.example.com", None).await;
        setup.fake.until(slow).await;
        let browser = setup.browser();
        browser.remove_account(&setup.channel).await;
        go_on.send(None).unwrap();
        assert_eq!(
            setup.error(&post, "failed").await,
            "This channel is not connected any more.",
            "{slow}"
        );
        assert_eq!(setup.fake.count(POST), 0);
        assert_eq!(browser.accounts().await, json!([]));
    }
}

/// Each session gives the next one only once.
#[tokio::test]
async fn two_requests_that_renew_a_session_at_once_do_not_lose_it() {
    let setup = Setup::bluesky().await;
    setup.fake.service().bluesky.expire();
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(REFRESH, Reaction::Wait(ready));
    let post = setup.publish("Fresh bread", None).await;
    setup.fake.until(REFRESH).await;
    setup.fake.take();
    let (browser, channel) = (setup.browser(), &setup.channel);
    let check = async {
        let mut refreshed = browser.refresh_account(channel).await;
        json_body(&mut refreshed).await["error"].take()
    };
    let renew = async {
        setup.fake.until(ME).await;
        // Enough for it to ask for a session too, if it does not wait.
        tokio::time::sleep(Duration::from_millis(50)).await;
        go_on.send(None).unwrap();
    };
    let (error, ()) = tokio::join!(check, renew);
    assert_eq!(error, Value::Null);
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.count(REFRESH), 0);
    assert_eq!(setup.fake.count(LOG_IN), 0);
    // What the database has now works.
    setup.fake.take();
    browser.refresh_account(channel).await;
    assert_eq!(setup.fake.take(), [ME, RECORD]);
}

#[tokio::test]
async fn an_app_password_that_was_deleted_has_to_be_replaced() {
    let setup = Setup::bluesky().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    let note =
        "Bluesky does not accept the app password any more. Replace it in the settings of Piggy.";
    {
        let bluesky = &mut setup.fake.service().bluesky;
        bluesky.forget_sessions();
        bluesky
            .passwords
            .retain(|(password, _)| *password != PASSWORD);
    }
    let post = setup.publish("Fresh bread", None).await;
    assert_eq!(setup.error(&post, "failed").await, note);
    assert_eq!(browser.accounts().await[0]["error"], note);
    assert_eq!(browser.channel_data(channel).await["state"], "reconnect");

    let again = browser
        .connect_bluesky(&setup.fake, HANDLE, NEW_PASSWORD)
        .await;
    assert_eq!(again, *channel);
    browser.retry(&post, "Fresh bread", channel).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.out(), ["Fresh bread"]);
}

/// The account can have another server from one day to the next.
#[tokio::test]
async fn piggy_follows_an_account_to_another_server() {
    let setup = Setup::bluesky().await;
    setup.server.move_account(NOWHERE).await;
    let post = setup.publish("Fresh bread", None).await;
    assert_eq!(setup.error(&post, "published").await, Value::Null);
    // From now on, it goes there at once.
    assert_eq!(setup.fake.take(), [DOCUMENT, ME, RULE, POST]);
    let post = setup.publish("Fresh cake", None).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.take(), [ME, RULE, POST]);

    // Its old server is still there, and says that it is gone.
    let gone = json!({ "handle": HANDLE, "active": false, "status": "deactivated" });
    setup.fake.next(ME, Reaction::Answer(200, &[], gone));
    let browser = setup.browser();
    let mut refreshed = browser.refresh_account(&setup.channel).await;
    let error = json_body(&mut refreshed).await["error"].take();
    assert_eq!(
        error,
        "This account is not active on Bluesky (deactivated), so nothing can be published on it."
    );
}

/// Its old server is still there, and does not know the account any more.
#[tokio::test]
async fn piggy_leaves_a_server_that_refuses_an_account() {
    let setup = Setup::bluesky().await;
    let port = setup.fake.options().bluesky_api.port().unwrap();
    let homes = ["localhost", "127.0.0.1"].map(|host| format!("{host}:{port}"));
    let move_from = |old: usize| {
        let bluesky = &mut setup.fake.service().bluesky;
        bluesky.old_home = Some(homes[old].clone());
        bluesky.home = Some(format!("http://{}", homes[1 - old]));
    };
    move_from(0);
    let old = format!("http://{}/", homes[0]);
    setup.server.move_account(&old).await;
    let post = setup.publish("Fresh bread", None).await;
    assert_eq!(setup.error(&post, "published").await, Value::Null);
    assert_eq!(setup.fake.take(), [ME, DOCUMENT, ME, RULE, POST]);

    // A post can be all that Piggy wants to know.
    setup.fake.next(POST, problem());
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(RECORD, Reaction::Wait(ready));
    let post = setup.publish("Fresh cake", None).await;
    setup.fake.until(RECORD).await;
    move_from(1);
    go_on.send(None).unwrap();
    assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
    let looks = [ME, RULE, POST, RECORD, DOCUMENT, RECORD, RECORD];
    assert_eq!(setup.fake.take(), looks);

    // An account that was not moved is refused at once.
    let refusal = json!({ "error": "InvalidRequest", "message": "No" });
    setup.fake.next(ME, Reaction::Answer(400, &[], refusal));
    let post = setup.publish("Fresh rolls", None).await;
    let error = setup.error(&post, "failed").await;
    assert_eq!(error, "Bluesky refused this: No");
    assert_eq!(setup.fake.take(), [ME, DOCUMENT]);
}

#[tokio::test]
async fn a_scheduled_post_waits_for_its_time_at_piggy() {
    let setup = Setup::bluesky().await;
    let at = unix_now() + 1;
    let post = setup.publish("Fresh bread", Some(at)).await;
    let last = setup.publish("Fresh rolls", later()).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["due_at"], at);
    assert!(delivery["published_at"].as_i64().unwrap() >= at);
    assert_eq!(setup.out(), ["Fresh bread"]);
    setup.wait(&last, "pending").await;
}

#[tokio::test]
async fn a_rate_limit_of_bluesky_delays_a_post() {
    let setup = Setup::bluesky().await;
    // Bluesky says it in two ways, and one of them is a time.
    let headers = &[("retry-after", "2"), ("ratelimit-reset", "1798632000")];
    let error = json!({ "error": "RateLimitExceeded", "message": "Rate Limit Exceeded" });
    setup.fake.next(POST, Reaction::Answer(429, headers, error));
    let start = unix_now();
    let post = setup.publish("Fresh bread", None).await;
    let has_error = |delivery: &Value| delivery["error"].is_string();
    let browser = setup.browser();
    let delivery = browser.wait_until(&post, &setup.channel, has_error).await;
    assert_eq!(delivery["state"], "pending");
    assert_eq!(
        delivery["error"],
        "Bluesky takes no more requests for now, because there were too many. Piggy tries again."
    );
    let delivery = setup.wait(&post, "published").await;
    assert!(delivery["published_at"].as_i64().unwrap() >= start + 2);
    let attempts = setup.attempts();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0], attempts[1]);
}

/// Everything before the post can happen again.
#[tokio::test]
async fn a_problem_before_the_post_does_not_stop_it() {
    let setup = Setup::bluesky().await;
    for (request, reaction) in [
        (RESOLVE, problem()),
        (RESOLVE, Reaction::Lost),
        (RULE, problem()),
        (RULE, Reaction::Lost),
        (REFRESH, problem()),
        (
            REFRESH,
            Reaction::Answer(429, &[("retry-after", "1")], json!({})),
        ),
    ] {
        let has_expired = request == REFRESH;
        if has_expired {
            setup.fake.service().bluesky.expire();
        }
        setup.fake.next(request, reaction);
        let post = setup.publish("Hello @cafe.example.com", None).await;
        assert_eq!(setup.error(&post, "published").await, Value::Null);
    }
    assert_eq!(setup.out().len(), 6);
    let is_mention = |post: &Value| post["facets"].as_array().unwrap().len() == 1;
    assert!(setup.posts().iter().all(is_mention));
}

#[tokio::test]
async fn a_post_whose_answer_got_lost_is_found_by_its_key() {
    // Piggy looks at once, and later again if it cannot tell then.
    for is_found_later in [false, true] {
        let setup = Setup::bluesky().await;
        setup.fake.next(POST, Reaction::Lost);
        if is_found_later {
            setup.fake.next(RECORD, problem());
        }
        let post = setup.publish_thread(&["One", "Two"]).await;
        let delivery = setup.browser().outcome(&post, &setup.channel).await;
        assert_eq!(
            (&delivery["state"], &delivery["error"]),
            (&json!("published"), &Value::Null)
        );
        assert_eq!(delivery["parts"].as_array().unwrap().len(), 2);
        assert_eq!(delivery["parts"][0], delivery["remote_id"]);
        assert_eq!(setup.fake.count(POST), 1);
        assert_eq!(setup.out(), ["One", "Two"]);
        let looks = 1 + usize::from(is_found_later);
        assert_eq!(setup.fake.count(RECORD), looks);
    }
}

#[tokio::test]
async fn a_post_that_is_certainly_not_there_was_not_published() {
    let setup = Setup::bluesky().await;
    setup.fake.next(POST, problem());
    let post = setup.publish_thread(&["One", "Two"]).await;
    let delivery = setup.browser().outcome(&post, &setup.channel).await;
    assert_eq!(
        (&delivery["state"], &delivery["error"]),
        (&json!("failed"), &json!(NOT_THERE))
    );
    assert_eq!(setup.fake.count(POST), 1);
    setup.fake.take();

    // Only a clear answer says that.
    let broken = json!({ "error": "InvalidRequest", "message": "Could not find repo" });
    for reaction in [
        Reaction::Answer(400, &[], broken),
        Reaction::Answer(404, &[], json!({})),
        Reaction::Answer(200, &[], json!({ "value": null })),
    ] {
        setup.fake.next(POST, Reaction::Lost);
        // This one is for the look at once.
        setup.fake.next(RECORD, problem());
        setup.fake.next(RECORD, reaction);
        let post = setup.publish("Fresh bread", None).await;
        let (browser, channel) = (setup.browser(), &setup.channel);
        let delivery = browser.wait_until(&post, channel, could_not_look).await;
        assert_eq!(delivery["state"], "unknown");
        let sql = "UPDATE delivery SET check_at = unixepoch() WHERE state = 'unknown' RETURNING 1";
        setup.server.sql(sql).await;
        setup.server.app.publisher.wake();
        assert_eq!(setup.error(&post, "published").await, Value::Null);
        assert_eq!(setup.fake.count(POST), 1);
        setup.fake.take();
    }
}

/// Only the server of the account can say that it did not take a post, or that it did.
#[tokio::test]
async fn an_answer_that_makes_no_sense_says_nothing_about_the_post() {
    let setup = Setup::bluesky().await;
    let results = |names: &[&str]| {
        let results = names.iter().map(|name| json!({ "uri": name }));
        json!({ "results": results.collect::<Vec<_>>() })
    };
    let other = format!("at://{BAKERY}/app.bsky.feed.post/3aaaaaaaaaaaa");
    for (status, body) in [
        // Something on the way, such as a proxy or a firewall.
        (400, json!("Bad Request")),
        (403, json!({})),
        (404, json!({ "message": "Not found" })),
        (413, json!({ "error": 413 })),
        (200, json!({})),
        (200, json!("Welcome")),
        (
            200,
            json!({ "error": "InvalidRequest", "message": "Not valid" }),
        ),
        (200, results(&[])),
        (200, results(&[&other])),
        (200, results(&[&other, &other])),
        (200, json!({ "results": [{}] })),
    ] {
        // The look at once does not help, and the next one says that there is nothing.
        setup
            .fake
            .next(POST, Reaction::Answer(status, &[], body.clone()));
        setup.fake.next(RECORD, problem());
        let post = setup.publish("Fresh bread", None).await;
        assert_eq!(setup.error(&post, "failed").await, NOT_THERE, "{body}");
        let all = [ME, RULE, POST, RECORD, RECORD];
        assert_eq!(setup.fake.take(), all, "{body}");
    }
    assert_eq!(setup.out(), [""; 0]);

    // The same goes for a look.
    let wrong = json!({ "uri": other, "value": { "text": "Fresh rolls" } });
    setup.fake.next(POST, problem());
    setup.fake.next(RECORD, Reaction::Answer(200, &[], wrong));
    let post = setup.publish("Fresh bread", None).await;
    assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
}

/// The user, or another program, deleted a part of the thread before Piggy looked.
#[tokio::test]
async fn one_post_of_a_thread_shows_that_all_of_them_arrived() {
    // Who can reply is a record of its own, and says nothing about them.
    for (deleted, state) in [
        (&["One"][..], "published"),
        (&["One", "Two", "Three"], "failed"),
    ] {
        let setup = Setup::bluesky().await;
        setup.fake.next(POST, Reaction::Lost);
        let (go_on, ready) = oneshot::channel();
        setup.fake.next(RECORD, Reaction::Wait(ready));
        let texts = &["One", "Two", "Three"];
        let settings = json!({ "replies": "nobody" });
        let post = setup.publish_with(texts, settings).await;
        setup.fake.until(RECORD).await;
        assert_eq!(setup.out(), *texts);
        setup.delete(deleted);
        go_on.send(None).unwrap();
        let delivery = setup.wait(&post, state).await;
        let parts = delivery["parts"].as_array().unwrap().len();
        assert_eq!(parts, if state == "published" { 3 } else { 0 });
        assert_eq!(setup.rules().len(), 1);
        assert_eq!(setup.fake.count(POST), 1);
    }
}

/// It stays on Bluesky, under the key that the next version has too.
#[tokio::test]
async fn who_can_reply_to_a_deleted_post_does_not_count_for_the_next_version() {
    let followers = json!([{ "$type": "app.bsky.feed.threadgate#followerRule" }]);
    for (rule, rules) in [
        ("everyone", vec![]),
        ("followers", vec![followers]),
        ("nobody", vec![json!([])]),
    ] {
        for is_restored in [false, true] {
            let mut setup = Setup::bluesky().await;
            let post = setup.browser().draft("", &[&setup.channel]).await;
            let mut before = vec![segment(&post, "")];
            let backup = setup.server.back_up().await;
            if !is_restored {
                setup.fake.next(POST, Reaction::Lost);
                (0..2).for_each(|_| setup.fake.next(RECORD, problem()));
            }
            let nobody = json!({ "replies": "nobody" });
            let old = setup
                .publish_version(&post, &before, &["Meet at 5"], nobody)
                .await;
            if is_restored {
                setup.wait(&post, "published").await;
                setup.delete(&["Meet at 5"]);
                setup = setup.crash().await.restore(backup);
            } else {
                let (browser, channel) = (setup.browser(), &setup.channel);
                browser.wait_until(&post, channel, could_not_look).await;
                setup.delete(&["Meet at 5"]);
                browser.resolve(&post, channel, false).await;
                setup.wait(&post, "failed").await;
                before = old;
            }
            let settings = json!({ "replies": rule });
            setup
                .publish_version(&post, &before, &["Meet at 6"], settings)
                .await;
            let delivery = setup.browser().outcome(&post, &setup.channel).await;
            let case = format!("{rule} {is_restored} {delivery}");
            assert_eq!(delivery["state"], "published", "{case}");
            assert_eq!(delivery["error"], Value::Null, "{case}");
            assert_eq!(setup.out(), ["Meet at 6"], "{case}");
            assert_eq!(setup.rules(), rules, "{case}");
            // The answer was clear enough.
            assert_eq!(setup.fake.take().last().unwrap(), POST, "{case}");
        }
    }
}

/// The posts and who can reply to them change together, or not at all.
#[tokio::test]
async fn a_version_that_bluesky_refuses_does_not_change_who_can_reply() {
    for (rule, action) in [("everyone", "delete"), ("followers", "update")] {
        let setup = Setup::bluesky().await;
        let post = setup.browser().draft("", &[&setup.channel]).await;
        let draft = [segment(&post, "")];
        let backup = setup.server.back_up().await;
        let nobody = json!({ "replies": "nobody" });
        setup
            .publish_version(&post, &draft, &["Meet at 5"], nobody)
            .await;
        setup.wait(&post, "published").await;
        let setup = setup.crash().await.restore(backup);
        let settings = json!({ "replies": rule });
        setup
            .publish_version(&post, &draft, &["Meet at 6"], settings)
            .await;
        let delivery = setup.browser().outcome(&post, &setup.channel).await;
        assert_eq!(delivery["error"], OTHER_VERSION);
        let request = setup.fake.last(POST);
        let action = format!("com.atproto.repo.applyWrites#{action}");
        assert_eq!(request["writes"][1]["$type"], action);
        assert_eq!(setup.out(), ["Meet at 5"]);
        assert_eq!(setup.rules(), [json!([])]);
    }
}

/// The server answers with a problem of its own if there is a post with the key already.
#[tokio::test]
async fn a_retry_has_the_same_keys_and_publishes_nothing_twice() {
    let setup = Setup::bluesky().await;
    let browser = setup.browser();
    let post = browser.draft("Fresh bread", &[&setup.channel]).await;
    for _ in 0..2 {
        setup.fake.next(POST, problem());
        browser.retry(&post, "Fresh bread", &setup.channel).await;
        assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
    }
    // The first attempt was only slow.
    let attempts = setup.attempts();
    assert_eq!(attempts[0], attempts[1]);
    let first = format!("at://{BAKERY}/app.bsky.feed.post/{}", attempts[0][0]);
    assert!(setup.arrive(0));
    // It arrives right after Piggy has looked for it.
    setup.hide_next();
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["remote_id"], first);
    assert_eq!(delivery["error"], Value::Null);
    assert_eq!(setup.attempts()[2], attempts[0]);
    assert_eq!(setup.out(), ["Fresh bread"]);
}

/// Piggy cannot mix up the two, because it looks for a key.
#[tokio::test]
async fn a_retry_on_bluesky_does_not_wait_for_another_post() {
    let setup = Setup::bluesky().await;
    setup.fake.next(POST, problem());
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "failed").await;
    setup.fake.take();
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(POST, Reaction::Wait(ready));
    let other = setup.publish("Fresh bread", None).await;
    setup.fake.until(POST).await;
    let browser = setup.browser();
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    assert_eq!(setup.error(&post, "published").await, Value::Null);
    setup.wait(&other, "submitting").await;
    go_on.send(None).unwrap();
    setup.wait(&other, "published").await;
}

/// Bluesky takes only one of the two, because they have the same keys.
#[tokio::test]
async fn a_post_and_its_edited_retry_are_not_both_online() {
    let (all, nobody) = (json!({ "replies": null }), json!({ "replies": "nobody" }));
    let versions = [
        (&["Meet at 5"][..], &all, &["Meet at 6"][..], &all),
        (&["One", "Two", "Three"], &all, &["One"], &all),
        (&["One"], &all, &["One", "Two"], &all),
        (&["Meet at 5"], &nobody, &["Meet at 6"], &all),
        (&["Meet at 5"], &all, &["Meet at 5"], &nobody),
    ];
    // When the first one arrives, compared to the look before the second one.
    for arrival in ["before", "after", "never"] {
        for (old, old_rule, new, new_rule) in versions {
            let setup = Setup::bluesky().await;
            setup.fake.next(POST, problem());
            let post = setup.browser().draft("", &[&setup.channel]).await;
            let draft = [segment(&post, "")];
            let rule = old_rule.clone();
            let before = setup.publish_version(&post, &draft, old, rule).await;
            assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
            if arrival != "never" {
                assert!(setup.arrive(0));
            }
            if arrival == "after" {
                (0..old.len().max(new.len())).for_each(|_| setup.hide_next());
            }
            let rule = new_rule.clone();
            setup.publish_version(&post, &before, new, rule).await;
            let delivery = setup.wait(&post, "published").await;
            let has_arrived = arrival != "never";
            let (out, error) = match has_arrived {
                true => (old, json!(HAD_ARRIVED)),
                false => (new, Value::Null),
            };
            let case = format!("{arrival}: {old:?} {new:?}");
            assert_eq!(setup.out(), out, "{case}");
            assert_eq!(delivery["error"], error, "{case}");
            let segments = delivery["content"]["segments"].as_array().unwrap();
            let shown: Vec<&Value> = segments.iter().map(|segment| &segment["text"]).collect();
            assert_eq!(shown, out, "{case}");
            assert_eq!(delivery["parts"].as_array().unwrap().len(), out.len());
            assert_eq!(delivery["doubt"], Value::Null);
            // The first one can still arrive after the second one.
            assert!(!setup.arrive(0), "{case}");
            assert_eq!(
                setup.fake.count(POST),
                if arrival == "before" { 1 } else { 2 }
            );
        }
    }
}

/// Only the user knows which of the two they wanted, and only one of them can be there.
#[tokio::test]
async fn piggy_knows_which_version_of_a_post_is_there() {
    for is_wanted in [true, false] {
        other_version(is_wanted).await;
    }
}

async fn other_version(is_wanted: bool) {
    let setup = Setup::bluesky().await;
    let post = setup.browser().draft("Meet at 4", &[&setup.channel]).await;
    let none = || json!({});
    let mut before = vec![segment(&post, "Meet at 4")];
    for text in ["Meet at 5", "Meet at 6", "Meet at 7"] {
        setup.fake.next(POST, problem());
        before = setup.publish_version(&post, &before, &[text], none()).await;
        assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
    }
    // The one before the last one is not known any more, but it is certainly not the last one.
    assert!(setup.arrive(1));
    let last = before.clone();
    before = setup
        .publish_version(&post, &before, &["Meet at 8"], none())
        .await;
    let delivery = setup.browser().outcome(&post, &setup.channel).await;
    assert_eq!(delivery["state"], "unknown");
    assert_eq!(delivery["error"], OTHER_VERSION);
    assert_eq!(delivery["content"]["segments"][0]["text"], last[0]["text"]);
    assert_eq!(setup.out(), ["Meet at 6"]);
    let address = &setup.attempts()[1][0];
    let address = format!("https://bsky.app/profile/{BAKERY}/post/{address}");
    assert_eq!(delivery["url"], address);

    // Piggy still knows that when the user says what they have found.
    let (browser, channel) = (setup.browser(), &setup.channel);
    if is_wanted {
        browser.resolve(&post, channel, true).await;
        assert_eq!(setup.error(&post, "published").await, IS_OTHER_VERSION);
    } else {
        // They have deleted it.
        setup.fake.service().bluesky.records.clear();
        browser.resolve(&post, channel, false).await;
        assert_eq!(setup.wait(&post, "failed").await["url"], Value::Null);
        let text = last[0]["text"].as_str().unwrap();
        browser.push(save(&post, &before, &last)).await;
        browser.retry(&post, text, channel).await;
        assert_eq!(setup.error(&post, "published").await, Value::Null);
        assert_eq!(setup.out(), [text]);
    }
}

/// The user, or another program, deleted the beginning of the longer one before Piggy looked again.
#[tokio::test]
async fn piggy_looks_for_all_posts_of_both_versions() {
    let setup = Setup::bluesky().await;
    let (go_on, ready) = oneshot::channel();
    let (old, new) = (&["One", "Two"], &["New"]);
    let post = setup.publish_two(old, new, Reaction::Wait(ready)).await;
    setup.delete(&["One"]);
    go_on.send(None).unwrap();
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], HAD_ARRIVED);
    assert_eq!(delivery["parts"].as_array().unwrap().len(), 2);
    assert_eq!(setup.out(), ["Two"]);
}

/// Piggy asks for each post once, so it does not take that one for another version.
#[tokio::test]
async fn an_attempt_can_arrive_while_piggy_looks_for_it() {
    let setup = Setup::bluesky().await;
    setup.fake.next(POST, problem());
    let post = setup.publish("One", None).await;
    assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
    let looks = setup.fake.count(RECORD);
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(RECORD, works());
    setup.fake.next(RECORD, Reaction::Wait(ready));
    let draft = [segment(&post, "One")];
    let new = &["New", "Two"];
    setup.publish_version(&post, &draft, new, json!({})).await;
    let wait = async {
        while setup.fake.count(RECORD) < looks + 2 {
            time::sleep(Duration::from_millis(5)).await;
        }
    };
    time::timeout(Duration::from_secs(5), wait).await.unwrap();
    assert!(setup.arrive(0));
    go_on.send(None).unwrap();
    let delivery = setup.browser().outcome(&post, &setup.channel).await;
    assert_eq!(delivery["state"], "published");
    assert_eq!(delivery["error"], HAD_ARRIVED);
    assert_eq!(setup.out(), ["One"]);
}

/// Another question could get no answer, and Piggy would not know any more what it has seen.
#[tokio::test]
async fn one_answer_shows_which_version_is_there() {
    let setup = Setup::bluesky().await;
    let (go_on, ready) = oneshot::channel();
    let (old, new) = (&["Meet at 5"], &["Meet at 6"]);
    let post = setup.publish_two(old, new, Reaction::Wait(ready)).await;
    setup.fake.next(RECORD, problem());
    go_on.send(None).unwrap();
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], HAD_ARRIVED);
    assert_eq!(delivery["content"]["segments"][0]["text"], "Meet at 5");
}

/// Piggy does not know what was in it, and the user has deleted its beginning.
#[tokio::test]
async fn piggy_finds_the_rest_of_a_version_that_it_has_forgotten() {
    let setup = Setup::bluesky().await;
    let post = setup.browser().draft("", &[&setup.channel]).await;
    let mut before = vec![segment(&post, "")];
    for texts in [["One", "Two"], ["Other", "End"]] {
        setup.fake.next(POST, problem());
        before = setup
            .publish_version(&post, &before, &texts, json!({}))
            .await;
        assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
    }
    assert!(setup.arrive(0));
    setup.delete(&["One"]);
    setup
        .publish_version(&post, &before, &["New"], json!({}))
        .await;
    let delivery = setup.browser().outcome(&post, &setup.channel).await;
    assert_eq!(delivery["state"], "unknown");
    assert_eq!(delivery["error"], OTHER_VERSION);
    assert_eq!(setup.out(), ["Two"]);
}

/// The user can look faster than Piggy.
#[tokio::test]
async fn piggy_remembers_another_version_if_it_cannot_look_again() {
    let setup = Setup::bluesky().await;
    let post = setup
        .publish_two(&["Meet at 5"], &["Meet at 6"], problem())
        .await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    browser.wait_until(&post, channel, could_not_look).await;
    browser.resolve(&post, channel, true).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["content"]["segments"][0]["text"], "Meet at 6");
    assert_eq!(delivery["error"], IS_OTHER_VERSION);
    assert_eq!(setup.out(), ["Meet at 5"]);
}

/// They can have deleted only its beginning. The rest of it would be an answer to the next version then.
#[tokio::test]
async fn the_answer_of_the_user_does_not_forget_a_longer_version() {
    let setup = Setup::bluesky().await;
    let (old, new) = (&["One", "Two"], &["New"]);
    let post = setup.publish_two(old, new, problem()).await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    browser.wait_until(&post, channel, could_not_look).await;
    setup.delete(&["One"]);
    browser.resolve(&post, channel, false).await;
    setup.wait(&post, "failed").await;
    browser.retry(&post, "New", channel).await;
    assert_eq!(setup.error(&post, "published").await, HAD_ARRIVED);
    assert_eq!(setup.out(), ["Two"]);
}

/// The same with the longer one last, and with an account that Piggy cannot ask any more.
#[tokio::test]
async fn the_answer_of_the_user_does_not_forget_the_longer_one_of_two() {
    let setup = Setup::bluesky().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    setup.fake.next(POST, problem());
    let post = setup.publish("Old", None).await;
    setup.wait(&post, "failed").await;
    let (old, long) = ([segment(&post, "Old")], ["One", "Two"]);
    setup.fake.next(POST, Reaction::Lost);
    let limit = json!({ "error": "RateLimitExceeded" });
    let limit = Reaction::Answer(429, &[("retry-after", "300")], limit);
    for reaction in [works(), works(), problem(), limit] {
        setup.fake.next(RECORD, reaction);
    }
    let before = setup.publish_version(&post, &old, &long, json!({})).await;
    browser.wait_until(&post, channel, could_not_look).await;
    browser.remove_account(channel).await;
    browser.check().await;
    let is_asked = |delivery: &Value| delivery["check_at"].is_null();
    let delivery = browser.wait_until(&post, channel, is_asked).await;
    assert_eq!(delivery["state"], "unknown");
    setup.delete(&["One"]);
    browser.resolve(&post, channel, false).await;
    setup.wait(&post, "failed").await;
    browser.connect_bluesky(&setup.fake, HANDLE, PASSWORD).await;
    setup
        .publish_version(&post, &before, &["New"], json!({}))
        .await;
    assert_eq!(setup.error(&post, "published").await, HAD_ARRIVED);
    assert_eq!(setup.out(), ["Two"]);
}

/// Piggy knows then that the first attempt has not arrived, although it still could.
#[tokio::test]
async fn a_problem_before_an_edited_retry_says_nothing_about_the_first_attempt() {
    let setup = Setup::bluesky().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    setup.fake.next(POST, problem());
    let post = setup.publish("Meet at 5", None).await;
    setup.wait(&post, "failed").await;
    let (old, new) = (segment(&post, "Meet at 5"), segment(&post, "Meet at 6"));
    browser.push(save(&post, &[old], &[new])).await;
    setup.fake.service().bluesky.status = Some("suspended");
    browser.retry(&post, "Meet at 6", channel).await;
    let delivery = setup.wait(&post, "failed").await;
    assert_eq!(delivery["content"]["segments"][0]["text"], "Meet at 6");
    assert_eq!(
        delivery["error"],
        "This account is not active on Bluesky (suspended), so nothing can be published on it."
    );

    // Another retry looks for it again, also if it is for later.
    setup.fake.service().bluesky.status = None;
    setup.fake.take();
    let request = publish(&post, "Meet at 6", later(), &[channel]);
    browser.push(request).await;
    let has_looked = |delivery: &Value| delivery["check_at"] == delivery["due_at"];
    let delivery = browser.wait_until(&post, channel, has_looked).await;
    assert_eq!(delivery["state"], "pending");
    assert_eq!(setup.fake.take(), [RECORD]);
    browser.unschedule(&post, channel).await;
    let delivery = setup.wait(&post, "canceled").await;
    assert_eq!(delivery["content"]["segments"][0]["text"], "Meet at 6");
    assert_eq!(setup.fake.take(), [""; 0]);
    assert_eq!(setup.out(), [""; 0]);
}

/// Piggy has looked for the first attempt already, so the restored server does not have to do that before.
#[tokio::test]
async fn an_edited_retry_that_waits_survives_a_restored_backup() {
    let setup = Setup::bluesky().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    setup.fake.next(POST, problem());
    // The first one is for the look at once.
    (0..2).for_each(|_| setup.fake.next(RECORD, problem()));
    let post = setup.publish("Meet at 5", None).await;
    browser.wait_until(&post, channel, could_not_look).await;
    let backup = setup.server.back_up().await;
    browser.check().await;
    setup.wait(&post, "failed").await;
    let (old, new) = (segment(&post, "Meet at 5"), segment(&post, "Meet at 6"));
    browser.push(save(&post, &[old], &[new])).await;
    let request = publish(&post, "Meet at 6", later(), &[channel]);
    browser.push(request).await;
    let has_looked = |delivery: &Value| delivery["check_at"] == delivery["due_at"];
    browser.wait_until(&post, channel, has_looked).await;
    let (id, waiting) = browser.rows("delivery").await.remove(0);
    drop(browser);

    // It waits before the next look.
    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    setup.wait(&post, "unknown").await;
    browser.restore(&id, waiting.clone(), 0).await;
    let delivery = browser.wait_until(&post, &setup.channel, has_looked).await;
    for field in ["state", "content", "due_at"] {
        assert_eq!(delivery[field], waiting[field], "{field}");
    }
}

/// The keys come from the post. So Piggy finds a request that it has forgotten, whatever went out before that one.
#[tokio::test]
async fn a_lost_request_is_found_without_the_ones_before_it() {
    for (is_first_known, text) in [
        (true, "Fresh bread"),
        (true, "Fresh cake"),
        (false, "Fresh bread"),
        (false, "Fresh cake"),
    ] {
        let setup = Setup::bluesky().await;
        let (browser, channel) = (setup.browser(), &setup.channel);
        let post = browser.draft("Fresh bread", &[channel]).await;
        let backup = setup.server.back_up().await;
        setup.fake.next(POST, problem());
        browser.retry(&post, "Fresh bread", channel).await;
        setup.wait(&post, "failed").await;
        let (row, known) = browser.rows("delivery").await.remove(0);
        let (old, new) = (segment(&post, "Fresh bread"), segment(&post, text));
        browser.push(save(&post, &[old], &[new])).await;
        let request = publish(&post, text, None, &[channel]);
        browser.push(request.clone()).await;
        let remote_id = setup.wait(&post, "published").await["remote_id"].take();
        drop(browser);

        let setup = setup.crash().await.restore(backup);
        let browser = setup.browser();
        if is_first_known {
            browser.restore(&row, known, 0).await;
        }
        browser.restore(&id(), sent(&request, 0), 0).await;
        let delivery = browser.outcome(&post, &setup.channel).await;
        assert_eq!(delivery["error"], Value::Null, "{is_first_known} {text}");
        assert_eq!(delivery["remote_id"], remote_id);
    }
}

/// Another device published it before that, and nobody has told the server about that one.
#[tokio::test]
async fn a_request_that_the_server_has_forgotten_is_not_sent_twice() {
    let setup = Setup::bluesky().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    let post = browser.draft("Fresh bread", &[channel]).await;
    let backup = setup.server.back_up().await;
    let mut request = publish(&post, "Fresh bread", None, &[channel]);
    setup.fake.next(POST, problem());
    browser.retry(&post, "Fresh bread", channel).await;
    setup.wait(&post, "failed").await;
    browser.push(request.clone()).await;
    setup.wait(&post, "published").await;
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    request["resent"] = true.into();
    setup.browser().push(request).await;
    assert_eq!(setup.error(&post, "published").await, HAD_ARRIVED);
    assert_eq!(setup.out(), ["Fresh bread"]);
}

#[tokio::test]
async fn a_post_for_later_in_a_backup_is_not_published_twice() {
    let setup = Setup::bluesky().await;
    let setup = setup.publish_what_a_backup_has_for_later().await;
    assert_eq!(setup.out(), ["Fresh bread"]);
}

/// The backup only has the first attempt, and the browser sends the edited retry again.
#[tokio::test]
async fn an_edited_retry_that_the_server_has_lost_is_not_sent_twice() {
    let setup = Setup::bluesky().await;
    let (browser, channel) = (setup.browser(), &setup.channel);
    setup.fake.next(POST, problem());
    let post = setup.publish("Meet at 5", None).await;
    setup.wait(&post, "failed").await;
    let (old, new) = (segment(&post, "Meet at 5"), segment(&post, "Meet at 6"));
    browser.push(save(&post, &[old], &[new])).await;
    let backup = setup.server.back_up().await;
    let mut request = publish(&post, "Meet at 6", None, &[channel]);
    browser.push(request.clone()).await;
    setup.wait(&post, "published").await;
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    let attempts = setup.fake.count(POST);
    request["resent"] = true.into();
    setup.browser().push(request).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], HAD_ARRIVED);
    assert_eq!(delivery["content"]["segments"][0]["text"], "Meet at 6");
    assert_eq!(setup.fake.count(POST), attempts);
    assert_eq!(setup.out(), ["Meet at 6"]);
}

#[tokio::test]
async fn a_crash_while_a_thread_is_sent_does_not_publish_it_twice() {
    for has_arrived in [true, false] {
        let setup = Setup::bluesky().await;
        let (go_on, ready) = oneshot::channel();
        if has_arrived {
            setup.fake.next(POST, Reaction::Silent);
        } else {
            setup.fake.next(POST, Reaction::Wait(ready));
        }
        let post = setup.publish_thread(&["One", "Two"]).await;
        setup.wait(&post, "submitting").await;
        setup.fake.until(POST).await;
        while has_arrived && setup.out().is_empty() {
            tokio::task::yield_now().await;
        }
        let stopped = setup.crash().await;
        drop(go_on);
        stopped.fake.take();
        let setup = stopped.start();
        if has_arrived {
            let delivery = setup.wait(&post, "published").await;
            assert_eq!(delivery["error"], Value::Null);
            assert_eq!(delivery["parts"].as_array().unwrap().len(), 2);
        } else {
            assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
        }
        assert_eq!(setup.fake.count(POST), 0);
        assert_eq!(setup.out().len(), if has_arrived { 2 } else { 0 });
    }
}

#[tokio::test]
async fn an_app_password_and_the_tokens_never_leave_the_server_again() {
    let (log, _guard) = capture_log();
    let setup = Setup::bluesky().await;
    let (browser, fake, channel) = (setup.browser(), &setup.fake, &setup.channel);
    tracing::info!("the log works");
    let mut answers = Vec::new();
    // A server that repeats what it gets.
    let talkative = |status, secret: &str| {
        let message = format!("What is {secret}?");
        Reaction::Answer(status, &[], json!({ "error": message, "message": message }))
    };
    let tokens = || {
        let sql = "SELECT login FROM account";
        setup
            .server
            .app
            .db
            .call(move |conn| conn.query_row(sql, (), |row| row.get::<_, String>(0)))
    };
    for status in [400, 401, 429, 500] {
        fake.next(LOG_IN, talkative(status, PASSWORD));
        answers.push(browser.add_bluesky(HANDLE, PASSWORD).await);
        let login: Value = serde_json::from_str(&tokens().await.unwrap()).unwrap();
        let session = &login["session"];
        let access = session["access"].as_str().unwrap();
        fake.next(ME, talkative(status, access));
        answers.push(browser.refresh_account(channel).await);
        browser.connect_bluesky(fake, HANDLE, PASSWORD).await;
        fake.service().reactions.clear();
    }
    let wrong = json!({ "network": "bluesky", "handle": [], "password": PASSWORD }).to_string();
    answers.push(browser.send(Method::POST, "/api/accounts", wrong).await);
    answers.push(browser.add_bluesky(HANDLE, PASSWORD).await);
    for reaction in [talkative(400, "this"), Reaction::Lost] {
        fake.next(POST, reaction);
        let post = setup.publish("Look", None).await;
        browser.outcome(&post, channel).await;
    }
    for path in ["/api/accounts", "/api/sync/pull?since=0"] {
        answers.push(browser.send(Method::GET, path, Body::empty()).await);
    }
    for mut answer in answers {
        let body = String::from_utf8(read_body(&mut answer).await.to_vec()).unwrap();
        for secret in [PASSWORD, TOKEN] {
            assert!(!body.contains(secret), "{body}");
        }
    }
    let log = String::from_utf8(lock(&log).clone()).unwrap();
    assert!(log.contains("the log works"));
    for secret in [PASSWORD, TOKEN] {
        assert!(!log.contains(secret), "{log}");
    }
    // The database is where they are.
    assert!(tokens().await.unwrap().contains(TOKEN));
}
