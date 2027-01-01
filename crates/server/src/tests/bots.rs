//! Channels and groups that Piggy publishes to through a bot. Telegram is a fake one here.

use std::fs;

use rusqlite::Connection;
use serde_json::Map;
use tokio::sync::oneshot;

use super::{
    backups::sent,
    connections::capture_log,
    direct::Setup,
    fake::{Fake, KEY, Reaction, works},
    media::{MP4, PNG, upload, upload_png},
    publishing::{later, publish},
    sync::{Browser, id, save, segment, with_id},
    telegram::{BAKERS, Message, NEW_TOKEN, NEWS, OTHER_BOT, TEAM, TOKEN, administrator, member},
    *,
};
use crate::{
    auth::lock,
    channel, connection,
    id::Id,
    services::{Failure, File, Media, RemoteFile, Segment, Submission},
    time::unix_now,
};

const TEXT: &str = "POST sendMessage";
const ALBUM: &str = "POST sendMediaGroup";
/// What Piggy asks before it connects a chat or sends an album.
const CHECK: [&str; 3] = ["POST getMe", "POST getChat", "POST getChatMember"];
const LOOK: &str = "Look on Telegram, and then say here what you found.";
pub const MAY_BE_THERE: &str = "Telegram does not let Piggy look for posts, and this one may be there already. Look on Telegram, and then say here what you found.";

impl Browser<'_> {
    async fn add_chat(&self, token: &str, chat: &str) -> Response<Body> {
        let body = json!({ "network": "telegram", "token": token, "chat": chat });
        self.send(Method::POST, "/api/accounts", body.to_string())
            .await
    }

    /// Connects a chat of the fake Telegram, and returns the id of its channel.
    async fn connect_chat(&self, fake: &Fake, token: &str, chat: &str) -> String {
        let mut response = self.add_chat(token, chat).await;
        let account = json_body(&mut response).await;
        assert_eq!(response.status(), StatusCode::OK, "{account}");
        fake.take();
        account["channel"].as_str().unwrap().to_owned()
    }

    async fn find_chats(&self, token: &str) -> Response<Body> {
        let body = json!({ "token": token }).to_string();
        self.send(Method::POST, "/api/accounts/telegram/chats", body)
            .await
    }
}

impl Setup {
    /// A server that publishes to this chat of the fake Telegram.
    pub async fn telegram(chat: i64) -> Self {
        Self::connect(
            |_| (),
            async |browser: &Browser<'_>, fake: &Fake| {
                browser.connect_chat(fake, TOKEN, &chat.to_string()).await
            },
        )
        .await
    }

    fn sent(&self) -> Vec<Message> {
        self.fake.service().telegram.messages.clone()
    }

    pub fn sent_texts(&self) -> Vec<String> {
        self.sent()
            .into_iter()
            .map(|message| message.text)
            .collect()
    }

    /// Publishes a post with files and settings now, and returns its id.
    pub async fn publish_files(&self, text: &str, files: &[&str], settings: Value) -> String {
        self.publish_all(&[(text, files)], settings).await
    }

    /// Publishes a thread with files, and returns the id of the post.
    pub async fn publish_all(&self, posts: &[(&str, &[&str])], settings: Value) -> String {
        let browser = self.browser();
        let post = browser.draft(posts[0].0, &[&self.channel]).await;
        let ids = posts.iter().skip(1).map(|_| id());
        let ids: Vec<String> = [post.clone()].into_iter().chain(ids).collect();
        let segments = ids.iter().zip(posts);
        let segments = segments
            .map(|(id, (text, files))| json!({ "id": id, "text": text, "media_ids": files }));
        let segments: Vec<Value> = segments.collect();
        browser
            .push(save(&post, &[segment(&post, posts[0].0)], &segments))
            .await;
        let choice = json!({
            "type": "save_settings", "post": post, "channel": self.channel, "settings": settings,
        });
        browser.push(with_id(choice)).await;
        let mut request = publish(&post, "", None, &[&self.channel]);
        let segments = ids.iter().zip(posts).map(|(id, (text, files))| {
            let media = files.iter().map(|id| json!({ "id": id, "alt_text": "" }));
            json!({ "id": id, "text": text, "media": media.collect::<Vec<_>>() })
        });
        request["deliveries"][0]["segments"] = segments.collect();
        request["deliveries"][0]["settings"] = settings;
        assert_eq!(browser.push(request).await.0, Value::Null);
        post
    }

    /// Uploads images and a video, and returns their ids.
    pub async fn upload_files(&self) -> [String; 3] {
        let browser = self.browser();
        let files = [id(), id(), id()];
        for image in &files[..2] {
            upload_png(&browser, image).await;
        }
        let response = upload(&browser, &files[2], MP4).await;
        assert_eq!(response.status(), StatusCode::OK);
        files
    }

    /// What the publisher hands over for a post with an image, and the login that it uses.
    pub async fn submission(&self, image: &str) -> (services::Login, Submission) {
        let [channel, image] = [&self.channel, image].map(|id| Id::parse(id).unwrap());
        let read = move |conn: &mut Connection| {
            let stored = channel::read(conn, channel)?.unwrap();
            let login = connection::login(conn, stored.outlet())?.unwrap();
            Ok((login, stored))
        };
        let (login, channel) = self.server.app.db.call(read).await.unwrap();
        let media = Media {
            file: RemoteFile {
                id: String::new(),
                ..RemoteFile::default()
            },
            local: File {
                path: self.server.app.media.file(image),
                name: "bread.png".into(),
                mime: "image/png".into(),
                size: PNG.len() as u64,
                alt_text: String::new(),
            },
            is_video: false,
            alt_text: String::new(),
        };
        let submission = Submission {
            post: image,
            version: 0,
            key: image,
            channel,
            segments: vec![Segment {
                text: "Look".into(),
                media: vec![media],
            }],
            settings: Map::new(),
            reminder: false,
            due_at: None,
            until: unix_now() + 60,
            parts: Vec::new(),
            draft: None,
        };
        (login, submission)
    }
}

fn problem() -> Reaction {
    Reaction::Answer(503, &[], json!({}))
}

fn refusal(code: u16, reason: &str) -> Reaction {
    let error = json!({ "ok": false, "error_code": code, "description": reason });
    Reaction::Answer(code, &[], error)
}

/// Telegram takes the next message after some seconds.
fn limit(seconds: i64) -> Reaction {
    let error = json!({
        "ok": false, "error_code": 429, "description": "Too Many Requests",
        "parameters": { "retry_after": seconds },
    });
    Reaction::Answer(429, &[], error)
}

/// What a web server in front of Telegram says.
fn page(status: u16) -> Reaction {
    Reaction::Raw(status, "<html>Sorry</html>".into())
}

/// The answer to a request that worked.
fn done(result: Value) -> Reaction {
    Reaction::Answer(200, &[], json!({ "ok": true, "result": result }))
}

#[tokio::test]
async fn a_chat_becomes_a_channel() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    // People copy the link to a post.
    let link = " https://t.me/acmenews/12 ";
    let mut response = browser.add_chat(&format!(" {TOKEN}\n"), link).await;
    let account = json_body(&mut response).await;
    let channel = account["channel"].as_str().unwrap();
    assert_eq!(
        account,
        json!({
            "channel": channel, "network": "telegram", "bot": "acme_bot", "chat": NEWS.to_string(),
            "checked_at": account["checked_at"], "error": null,
        })
    );
    assert_eq!(fake.take(), CHECK);
    assert_eq!(
        browser.channel_data(channel).await,
        json!({
            "service": "direct", "platform": "telegram", "name": "Acme News",
            "handle": "acmenews", "kind": null, "state": "ready", "note": null,
            "text_limit": null, "reminders": "never", "default_reminder": false, "slots": null,
            "boards": null, "schema": null, "tools": [], "defaults": {},
        })
    );

    // The name of a chat can change, but not its id.
    let renamed = json!({ "id": NEWS, "type": "channel", "title": "Acme", "username": "acme_inc" });
    fake.service().telegram.chats[0] = renamed;
    let mut refreshed = browser.refresh_account(channel).await;
    assert_eq!(json_body(&mut refreshed).await["error"], Value::Null);
    let data = browser.channel_data(channel).await;
    assert_eq!(
        (&data["name"], &data["handle"]),
        (&json!("Acme"), &json!("acme_inc"))
    );
    for (token, chat) in [(NEW_TOKEN, "@acme_inc"), (TOKEN, "t.me/c/1234567890/5")] {
        assert_eq!(browser.connect_chat(&fake, token, chat).await, channel);
    }

    let group = browser
        .connect_chat(&fake, TOKEN, &BAKERS.to_string())
        .await;
    let data = browser.channel_data(&group).await;
    assert_eq!(
        (&data["name"], &data["handle"]),
        (&json!("The Bakers"), &Value::Null)
    );
    assert_eq!(browser.accounts().await.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_link_to_a_forum_topic_does_not_connect_the_whole_group() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    {
        let mut service = fake.service();
        let group = &mut service.telegram.chats[1];
        group["username"] = json!("bakers");
        group["is_forum"] = json!(true);
    }
    for link in ["https://t.me/bakers/5", "t.me/c/9876543210/5?single"] {
        let response = browser.add_chat(TOKEN, link).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            error(response).await,
            "Piggy cannot publish to a specific Telegram topic or thread. To publish to the group, enter its @username or ID, or let Piggy find it."
        );
    }
    assert_eq!(browser.accounts().await, json!([]));
    let group = browser.connect_chat(&fake, TOKEN, "@bakers").await;
    let id = BAKERS.to_string();
    assert_eq!(browser.connect_chat(&fake, TOKEN, &id).await, group);
}

#[tokio::test]
async fn a_bot_that_cannot_write_is_not_connected() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    let no_token = "Enter the token that BotFather gave you. It looks like 123456:ABC-DEF.";
    let not_shown = "Telegram does not show this chat to the bot. Make sure that it is the right chat, and that the bot is in it. Telegram refused this: Bad Request: chat not found.";
    let no_post = |name| {
        format!(
            "The bot @acme_bot may not publish in {name}. Make it an administrator of the channel who can post messages."
        )
    };
    for (token, chat, problem) in [
        ("", "@acmenews", no_token),
        ("123456", "@acmenews", no_token),
        // Piggy must not send anything to another address.
        ("123456:a/../../b", "@acmenews", no_token),
        (
            "123456:wrong",
            "@acmenews",
            "Telegram does not accept this bot token. Copy it again from BotFather.",
        ),
        (TOKEN, "@nobody", not_shown),
        (
            TOKEN,
            "",
            "Enter the @username of the channel or group, such as @acmenews, or the link to one of its posts. If it is private and has no posts yet, let Piggy find it.",
        ),
        (
            TOKEN,
            "https://t.me/+AbCdEfGh",
            "A link with an invitation does not say which chat it is for. Let Piggy find the chat, or enter the link to one of its posts.",
        ),
        (
            TOKEN,
            "@ada_l",
            "This is the chat with a person. Piggy publishes to channels and groups.",
        ),
        (TOKEN, "@other", &no_post("Other News")),
    ] {
        let response = browser.add_chat(token, chat).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error(response).await, problem, "{token} {chat}");
    }

    let gone_from = |reason| {
        format!(
            "Telegram refused this: Forbidden: bot {reason} chat. Let the bot write in the chat again, and then test the connection in the settings of Piggy."
        )
    };
    let left = "The bot @acme_bot is not in The Team. Add it to the group.".to_owned();
    let silent = |name| {
        format!(
            "The bot @acme_bot may not write in {name}. Let its members send messages, or make the bot an administrator."
        )
    };
    let mut restricted = member("restricted");
    restricted["is_member"] = json!(true);
    restricted["can_send_messages"] = json!(false);
    let mut gone = restricted.clone();
    gone["is_member"] = json!(false);
    let mut reader = administrator();
    reader["can_post_messages"] = json!(false);
    for (chat, me, problem) in [
        (NEWS, reader, no_post("Acme News")),
        (NEWS, member("member"), no_post("Acme News")),
        (NEWS, member("left"), no_post("Acme News")),
        (
            NEWS,
            member("kicked"),
            gone_from("was kicked from the channel"),
        ),
        (
            BAKERS,
            member("left"),
            gone_from("is not a member of the supergroup"),
        ),
        (
            BAKERS,
            member("kicked"),
            gone_from("was kicked from the supergroup"),
        ),
        (BAKERS, gone, gone_from("is not a member of the supergroup")),
        (TEAM, member("left"), left.clone()),
        (TEAM, member("kicked"), left),
        (BAKERS, restricted, silent("The Bakers")),
    ] {
        fake.service().telegram.members.insert(chat, me);
        let response = browser.add_chat(TOKEN, &chat.to_string()).await;
        assert_eq!(error(response).await, problem);
    }
    fake.service()
        .telegram
        .members
        .insert(BAKERS, member("member"));
    let quiet = json!({ "can_send_messages": false });
    fake.service().telegram.chats[1]["permissions"] = quiet;
    let response = browser.add_chat(TOKEN, &BAKERS.to_string()).await;
    assert_eq!(error(response).await, silent("The Bakers"));
    assert_eq!(browser.accounts().await, json!([]));

    // This is enough for a post without files.
    for (photos, videos, missing) in [
        (false, false, Some("images and videos")),
        (false, true, Some("images")),
        (true, false, Some("videos")),
        (true, true, None),
    ] {
        fake.service().telegram.chats[1]["permissions"] = json!({
            "can_send_messages": true, "can_send_photos": photos, "can_send_videos": videos,
        });
        let channel = browser
            .connect_chat(&fake, TOKEN, &BAKERS.to_string())
            .await;
        let note = missing.map(|missing| {
            format!(
                "The members of this group may not send {missing}, so Telegram refuses posts with them. Make the bot @acme_bot an administrator, and then test the connection."
            )
        });
        assert_eq!(browser.channel_data(&channel).await["note"], json!(note));
    }
}

#[tokio::test]
async fn piggy_finds_the_chats_of_a_bot() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    let mut nothing = browser.find_chats(TOKEN).await;
    assert_eq!(
        json_body(&mut nothing).await,
        json!({ "chats": [], "is_all": true })
    );

    {
        let telegram = &mut fake.service().telegram;
        let chat = |index: usize| telegram.chats[index].clone();
        let (news, bakers, team, other, person) = (chat(0), chat(1), chat(2), chat(3), chat(4));
        let added = |chat: &Value| {
            json!({ "update_id": 1, "my_chat_member": {
                "chat": chat, "date": 1, "new_chat_member": member("administrator"),
            } })
        };
        let removed = json!({ "update_id": 1, "my_chat_member": {
            "chat": other, "date": 1, "new_chat_member": member("kicked"),
        } });
        let text =
            |chat: &Value| json!({ "chat": chat, "date": 1, "text": "Nobody else may see it" });
        let mut moved = text(&team);
        moved["migrate_to_chat_id"] = json!(BAKERS);
        telegram.updates = vec![
            added(&news),
            added(&other),
            added(&team),
            json!({ "update_id": 1, "message": text(&person) }),
            json!({ "update_id": 1, "message": moved }),
            removed,
            json!({ "update_id": 1, "message": text(&bakers) }),
            json!({ "update_id": 1, "channel_post": text(&news) }),
            json!({ "update_id": 1, "message": text(&bakers) }),
            json!({ "update_id": 1, "poll": { "id": "1" } }),
        ];
    }
    fake.take();
    let mut found = browser.find_chats(&format!(" {TOKEN} ")).await;
    assert_eq!(
        json_body(&mut found).await,
        json!({ "is_all": true, "chats": [
            { "chat": BAKERS.to_string(), "name": "The Bakers", "handle": null, "is_channel": false },
            { "chat": NEWS.to_string(), "name": "Acme News", "handle": "acmenews", "is_channel": true },
        ] })
    );
    // Anything else would take the updates away from another program, or change which ones it gets.
    assert_eq!(fake.last("POST getUpdates"), json!({}));

    // Telegram begins with the oldest ones, so the new chat can be missing.
    {
        let updates = &mut fake.service().telegram.updates;
        let last = updates.last().unwrap().clone();
        updates.resize(100, last);
    }
    let mut found = json_body(&mut browser.find_chats(TOKEN).await).await;
    assert_eq!(found["is_all"], false);
    assert_eq!(found["chats"].take().as_array().unwrap().len(), 2);

    let wrong = browser.find_chats("123456:wrong").await;
    assert_eq!(wrong.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        error(wrong).await,
        "Telegram does not accept this bot token. Copy it again from BotFather."
    );
    let reason = "Conflict: can't use getUpdates method while webhook is active";
    fake.next("POST getUpdates", refusal(409, reason));
    assert_eq!(
        error(browser.find_chats(TOKEN).await).await,
        "Another program gets the messages of this bot, so Piggy cannot look for its chats. Enter the @username of the chat or the link to one of its posts, or make a bot that only Piggy uses."
    );
}

#[tokio::test]
async fn a_text_goes_out_with_its_settings() {
    let setup = Setup::telegram(NEWS).await;
    let post = setup
        .publish("Fresh *bread* https://acme.example", None)
        .await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    assert_eq!(delivery["url"], "https://t.me/acmenews/1");
    assert_eq!(delivery["parts"], json!(["1"]));
    assert!((unix_now() - delivery["published_at"].as_i64().unwrap()).abs() < 5);
    // Without a format, Telegram shows it as it was written.
    assert_eq!(
        setup.fake.last(TEXT),
        json!({ "chat_id": NEWS, "text": "Fresh *bread* https://acme.example" })
    );
    // Nothing is left to ask.
    assert_eq!(setup.fake.take(), [TEXT]);

    let settings = json!({
        "disable_notification": true, "disable_link_preview": true, "has_spoiler": true,
    });
    let post = setup.publish_files("Fresh cake", &[], settings).await;
    setup.wait(&post, "published").await;
    assert_eq!(
        setup.fake.last(TEXT),
        json!({
            "chat_id": NEWS, "text": "Fresh cake", "disable_notification": true,
            "link_preview_options": { "is_disabled": true },
        })
    );
}

#[tokio::test]
async fn images_and_videos_go_out_together_with_the_text() {
    let setup = Setup::telegram(BAKERS).await;
    let [image, other, video] = setup.upload_files().await;
    let (png, mp4) = (
        ("image/png".to_owned(), PNG.len()),
        ("video/mp4".to_owned(), MP4.len()),
    );
    let body = || {
        let service = setup.fake.service();
        String::from_utf8_lossy(&service.requests.last().unwrap().body).into_owned()
    };
    let has = |body: &str, name: &str, value: &str| {
        body.contains(&format!("name=\"{name}\"\r\n\r\n{value}\r\n"))
    };

    let post = setup.publish_files("Look", &[&image], json!({})).await;
    let delivery = setup.wait(&post, "published").await;
    // Only the members of the group can open it.
    assert_eq!(delivery["url"], "https://t.me/c/9876543210/1");
    assert!(body().contains(&format!("name=\"photo\"; filename=\"{image}.png\"")));
    assert!(!body().contains("has_spoiler"));
    assert_eq!(setup.fake.take(), ["POST sendPhoto"]);

    let settings = json!({ "has_spoiler": true, "disable_notification": true });
    let post = setup.publish_files("", &[&video], settings.clone()).await;
    setup.wait(&post, "published").await;
    for name in ["has_spoiler", "supports_streaming", "disable_notification"] {
        assert!(has(&body(), name, "true"), "{name}");
    }
    assert_eq!(setup.fake.take(), ["POST sendVideo"]);

    let files = [&*image, &*other, &*video];
    let post = setup.publish_files("An album", &files, settings).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["url"], "https://t.me/c/9876543210/3");
    assert_eq!(delivery["parts"], json!(["3"]));
    let media = json!([
        { "type": "photo", "media": "attach://file0", "caption": "An album", "has_spoiler": true },
        { "type": "photo", "media": "attach://file1", "has_spoiler": true },
        {
            "type": "video", "media": "attach://file2", "has_spoiler": true,
            "supports_streaming": true,
        },
    ]);
    let sent = body();
    let (_, sent) = sent.split_once("name=\"media\"\r\n\r\n").unwrap();
    let sent = sent.split_once("\r\n").unwrap().0;
    assert_eq!(serde_json::from_str::<Value>(sent).unwrap(), media);
    assert_eq!(setup.fake.take(), [&CHECK[..], &[ALBUM]].concat());

    let sent: Vec<_> = setup
        .sent()
        .into_iter()
        .map(|one| (one.text, one.files))
        .collect();
    assert_eq!(
        sent,
        [
            ("Look".to_owned(), vec![png.clone()]),
            (String::new(), vec![mp4.clone()]),
            ("An album".to_owned(), vec![png.clone()]),
            (String::new(), vec![png]),
            (String::new(), vec![mp4]),
        ]
    );
}

#[tokio::test]
async fn a_thread_is_a_chain_of_answers() {
    let setup = Setup::telegram(BAKERS).await;
    let post = setup.publish_thread(&["One", "Two", "Three"]).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    assert_eq!(delivery["parts"], json!(["1", "2", "3"]));
    let chain: Vec<_> = setup.sent().iter().map(|one| one.reply_to).collect();
    assert_eq!(chain, [None, Some(1), Some(2)]);
    assert_eq!(
        setup.fake.last(TEXT)["reply_parameters"],
        json!({ "message_id": 2 })
    );

    // A large chat can get a video later, and there is nothing to answer until then.
    let [_, _, video] = setup.upload_files().await;
    setup.fake.service().telegram.is_slow = true;
    setup.fake.take();
    let thread: [(&str, &[&str]); 2] = [("Four", &[&*video]), ("Five", &[])];
    let post = setup.publish_all(&thread, json!({})).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(
        delivery["error"],
        "The thread stopped after 1 of its 2 posts, and the rest is missing. Telegram still works on the video of the post before, so nothing can answer that one yet."
    );
    assert_eq!(
        (&delivery["url"], &delivery["parts"]),
        (&Value::Null, &json!(["0"]))
    );
    assert_eq!(
        setup.fake.take(),
        [&CHECK[..], &["POST sendVideo"]].concat()
    );
    // Nothing is missing if it is a single one.
    let post = setup.publish_files("Six", &[&video], json!({})).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
}

#[tokio::test]
async fn a_small_group_has_no_links() {
    let setup = Setup::telegram(TEAM).await;
    let post = setup.publish("Fresh bread", None).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(
        (&delivery["error"], &delivery["url"]),
        (&Value::Null, &Value::Null)
    );
}

#[tokio::test]
async fn a_post_without_an_answer_is_left_to_the_user() {
    let gone = "The connection to Telegram was interrupted.";
    let broken = "Telegram has a problem at the moment (503 Service Unavailable).";
    let nonsense = "Telegram gave an answer that makes no sense.";
    let answer = |status, json| Reaction::Answer(status, &[], json);
    let message = json!({ "message_id": 1, "date": 1, "chat": { "id": NEWS, "type": "channel" } });
    for (reaction, has_arrived, reason) in [
        (Reaction::Lost, true, gone),
        (problem(), false, broken),
        (
            page(502),
            false,
            "Telegram has a problem at the moment (502 Bad Gateway).",
        ),
        (page(200), false, nonsense),
        (
            answer(200, json!({ "ok": false, "result": message })),
            false,
            nonsense,
        ),
        (done(json!([message])), false, nonsense),
        // Only Telegram itself knows that it did nothing, and then it says why.
        (page(302), false, nonsense),
        (page(400), false, nonsense),
        (page(401), false, nonsense),
        (page(429), false, nonsense),
        (
            answer(429, json!({ "parameters": { "retry_after": 1 } })),
            false,
            nonsense,
        ),
        (
            answer(400, json!({ "ok": false, "description": "No" })),
            false,
            nonsense,
        ),
        (
            answer(
                403,
                json!({ "ok": false, "error_code": 400, "description": "No" }),
            ),
            false,
            nonsense,
        ),
    ] {
        let setup = Setup::telegram(NEWS).await;
        let browser = setup.browser();
        setup.fake.next(TEXT, reaction);
        let post = setup.publish("Fresh bread", None).await;
        let delivery = setup.wait(&post, "unknown").await;
        assert_eq!(
            delivery["error"],
            format!("{reason} The post may have arrived anyway. {LOOK}")
        );
        // Piggy asks at once, and has nothing left to try. So it says nothing else later.
        assert_eq!(delivery["check_at"], Value::Null);
        browser.check().await;
        assert_eq!(setup.wait(&post, "unknown").await, delivery);
        assert_eq!(setup.fake.take(), [TEXT]);
        let live = browser.retry(&post, "Fresh bread", &setup.channel).await;
        assert_eq!(
            live,
            "The post may be on Telegram already, so it was not sent there again."
        );

        assert_eq!(
            browser.resolve(&post, &setup.channel, has_arrived).await,
            Value::Null
        );
        if has_arrived {
            setup.wait(&post, "published").await;
            assert_eq!(setup.fake.take(), [""; 0]);
        } else {
            setup.wait(&post, "failed").await;
            assert_eq!(
                browser.retry(&post, "Fresh bread", &setup.channel).await,
                Value::Null
            );
            setup.wait(&post, "published").await;
        }
        assert_eq!(setup.sent_texts(), ["Fresh bread"]);
    }
}

#[tokio::test]
async fn the_user_is_asked_once_about_an_attempt() {
    let setup = Setup::telegram(NEWS).await;
    let browser = setup.browser();
    setup.fake.next(TEXT, problem());
    let post = setup.publish("Fresh bread", None).await;
    let delivery = setup.wait(&post, "unknown").await;
    // Without the account, a check could not find out anything either.
    browser.remove_account(&setup.channel).await;
    browser.check().await;
    assert_eq!(setup.wait(&post, "unknown").await, delivery);
    assert_eq!(
        browser.resolve(&post, &setup.channel, false).await,
        Value::Null
    );
    setup.wait(&post, "failed").await;
    browser.connect_chat(&setup.fake, TOKEN, "@acmenews").await;
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.take(), [TEXT]);

    // The answer says nothing about another text that may be there too.
    for (key, is_open) in [("coalesce(key, request)", 0), ("post_id", 1)] {
        let post = setup.publish("Fresh cake", None).await;
        setup.wait(&post, "published").await;
        let sql = format!(
            "UPDATE delivery SET state = 'unknown', doubt = json_object('content', json(content),
                'reminder', json('false'), 'due_at', NULL, 'submitted_at', 1, 'key', {key})
            WHERE post_id = '{post}' RETURNING 1"
        );
        setup.server.sql(&sql).await;
        browser.resolve(&post, &setup.channel, false).await;
        let sql = format!(
            "SELECT count(*) FROM delivery
            WHERE post_id = '{post}' AND state = 'failed' AND doubt IS NOT NULL"
        );
        assert_eq!(setup.server.sql(&sql).await, is_open, "{key}");
    }
}

/// Telegram cannot have published anything before it has the whole request.
#[tokio::test]
async fn an_upload_that_is_cut_off_is_tried_again() {
    let setup = Setup::telegram(BAKERS).await;
    let [image, ..] = setup.upload_files().await;
    let video = id();
    // More than the connection can hold until somebody reads it.
    let mut file = MP4.to_vec();
    file.resize(20_000_000, 0);
    let response = upload(&setup.browser(), &video, file).await;
    assert_eq!(response.status(), StatusCode::OK);
    for (method, files) in [
        ("POST sendVideo", &[&*video][..]),
        (ALBUM, &[&*image, &*video]),
    ] {
        let before = setup.sent().len();
        setup.fake.next(method, Reaction::Cut);
        let post = setup.publish_files("Look", files, json!({})).await;
        let waits = |delivery: &Value| delivery["error"] != Value::Null;
        let browser = setup.browser();
        let delivery = browser.wait_until(&post, &setup.channel, waits).await;
        assert_eq!(delivery["state"], "pending");
        assert_eq!(
            delivery["error"],
            "The connection to Telegram was interrupted. Piggy tries again."
        );
        setup.wait(&post, "published").await;
        assert_eq!(setup.fake.count(method), 2);
        assert_eq!(setup.sent().len(), before + files.len());
    }
}

#[tokio::test]
async fn a_crash_while_a_post_is_sent_leaves_it_to_the_user() {
    for has_arrived in [true, false] {
        let setup = Setup::telegram(NEWS).await;
        let (_go_on, ready) = oneshot::channel();
        let reaction = if has_arrived {
            Reaction::Silent
        } else {
            Reaction::Wait(ready)
        };
        setup.fake.next(TEXT, reaction);
        let post = setup.publish("Fresh bread", None).await;
        setup.fake.until(TEXT).await;
        while has_arrived && setup.sent().is_empty() {
            tokio::task::yield_now().await;
        }
        let stopped = setup.crash().await;
        stopped.fake.take();
        let setup = stopped.start();
        let delivery = setup.wait(&post, "unknown").await;
        assert_eq!(
            delivery["error"],
            format!(
                "Piggy was stopped while it sent this. The post may have arrived anyway. {LOOK}"
            )
        );
        assert_eq!(delivery["check_at"], Value::Null);
        assert_eq!(setup.fake.take(), [""; 0]);
        assert_eq!(setup.sent().len(), usize::from(has_arrived));
    }
}

#[tokio::test]
async fn a_thread_without_an_answer_is_never_continued() {
    let start = "The thread stopped after 1 of its 3 posts, and the rest";
    let setup = Setup::telegram(NEWS).await;
    for (reaction, end) in [
        (
            Reaction::Lost,
            "may be missing. The connection to Telegram was interrupted. The post may have arrived anyway.",
        ),
        (
            refusal(400, "Bad Request: No"),
            "is missing. Telegram refused this: Bad Request: No.",
        ),
        // Nobody waits that long.
        (
            limit(300),
            "is missing. Telegram takes no more requests for now, because there were too many.",
        ),
    ] {
        setup.fake.next(TEXT, works());
        setup.fake.next(TEXT, reaction);
        setup.fake.take();
        let post = setup.publish_thread(&["One", "Two", "Three"]).await;
        let delivery = setup.wait(&post, "published").await;
        assert_eq!(delivery["error"], format!("{start} {end}"));
        assert_eq!(delivery["check_at"], Value::Null);
        assert!(
            delivery["url"]
                .as_str()
                .unwrap()
                .starts_with("https://t.me/acmenews/")
        );
        assert_eq!(setup.fake.take(), [TEXT, TEXT]);
    }

    setup.fake.next(TEXT, works());
    setup.fake.next(TEXT, Reaction::Silent);
    let before = setup.sent().len();
    let post = setup.publish_thread(&["One", "Two", "Three"]).await;
    while setup.sent().len() < before + 2 {
        tokio::task::yield_now().await;
    }
    let stopped = setup.crash().await;
    stopped.fake.take();
    let setup = stopped.start();
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(
        delivery["error"],
        format!(
            "{start} may be missing. Piggy was stopped while it sent this. The post may have arrived anyway."
        )
    );
    assert_eq!(delivery["check_at"], Value::Null);
    assert_eq!(setup.fake.take(), [""; 0]);
}

/// Piggy cannot look for the second post itself.
#[tokio::test]
async fn a_browser_that_saw_more_of_a_published_thread_counts() {
    let setup = Setup::telegram(NEWS).await;
    let backup = setup.server.back_up().await;
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(TEXT, works());
    setup.fake.next(TEXT, Reaction::Wait(ready));
    let post = setup.publish_thread(&["One", "Two"]).await;
    let browser = setup.browser();
    let has_begun = |delivery: &Value| delivery["parts"] == json!(["1"]);
    browser.wait_until(&post, &setup.channel, has_begun).await;
    let (id, begun) = browser.rows("delivery").await.remove(0);
    go_on.send(None).unwrap();
    let complete = setup.wait(&post, "published").await;
    assert_eq!(complete["parts"], json!(["1", "2"]));
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    let browser = setup.browser();
    browser.restore(&id, begun.clone(), 0).await;
    let has_looked = |delivery: &Value| delivery["check_at"].is_null();
    let delivery = browser.wait_until(&post, &setup.channel, has_looked).await;
    assert_eq!(delivery["parts"], json!(["1"]));
    let error = delivery["error"].as_str().unwrap();
    assert!(error.contains("the rest may be missing"), "{error}");

    // This is another thread, whatever its request says.
    let mut other = complete.clone();
    other["parts"] = json!(["7", "8"]);
    browser.restore(&id, other, 0).await;
    let known = browser.delivery(&post, &setup.channel).await;
    assert_eq!(known, Some(delivery));
    // The one that saw less changes nothing any more.
    for known in [complete.clone(), begun] {
        browser.restore(&id, known, 0).await;
        let delivery = setup.wait(&post, "published").await;
        for field in ["parts", "error", "check_at", "url"] {
            assert_eq!(delivery[field], complete[field], "{field}");
        }
    }
}

#[tokio::test]
async fn a_limit_only_delays_a_post() {
    let setup = Setup::telegram(BAKERS).await;
    setup.fake.next(TEXT, limit(40));
    let post = setup.publish("Fresh bread", None).await;
    let is_delayed = |delivery: &Value| !delivery["check_at"].is_null();
    let browser = setup.browser();
    let delivery = browser.wait_until(&post, &setup.channel, is_delayed).await;
    assert_eq!(delivery["state"], "pending");
    assert_eq!(
        delivery["error"],
        "Telegram takes no more requests for now, because there were too many. Piggy tries again."
    );
    let wait = delivery["check_at"].as_i64().unwrap() - unix_now();
    assert!((35..=40).contains(&wait), "{wait}");
    setup.make_due().await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.sent_texts(), ["Fresh bread"]);

    // A server in between can say something else in the header.
    let Reaction::Answer(status, _, error) = limit(40) else {
        unreachable!()
    };
    let both = Reaction::Answer(status, &[("retry-after", "2")], error);
    setup.fake.next(TEXT, both);
    let post = setup.publish("Fresh cake", None).await;
    let delivery = browser.wait_until(&post, &setup.channel, is_delayed).await;
    assert!(delivery["check_at"].as_i64().unwrap() - unix_now() > 30);
    setup.make_due().await;
    setup.wait(&post, "published").await;

    // Nobody sends the rest of a thread later, so it waits a bit.
    setup.fake.next(TEXT, works());
    setup.fake.next(TEXT, limit(1));
    let post = setup.publish_thread(&["One", "Two"]).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    let sent = ["Fresh bread", "Fresh cake", "One", "Two"];
    assert_eq!(setup.sent_texts(), sent);

    // But not longer than a minute in all.
    setup.fake.next(TEXT, works());
    setup.fake.next(TEXT, limit(1));
    setup.fake.next(TEXT, limit(60));
    let post = setup.publish_thread(&["One", "Two"]).await;
    assert_eq!(
        setup.error(&post, "published").await,
        "The thread stopped after 1 of its 2 posts, and the rest is missing. Telegram takes no more requests for now, because there were too many."
    );
}

#[tokio::test]
async fn a_stop_ends_the_wait_of_a_thread() {
    let setup = Setup::telegram(NEWS).await;
    setup.fake.next(TEXT, works());
    // It waits for a whole minute, because the time of the requests does not count.
    setup.fake.next(TEXT, limit(60));
    let post = setup.publish_thread(&["One", "Two"]).await;
    while setup.fake.count(TEXT) < 2 {
        tokio::task::yield_now().await;
    }
    setup.server.app.publisher.stop();
    // That is no question for the user, because nothing was on its way.
    assert_eq!(
        setup.error(&post, "published").await,
        "The thread stopped after 1 of its 2 posts, and the rest is missing. Piggy was stopped while Telegram let it wait."
    );
    assert_eq!(setup.sent_texts(), ["One"]);
}

#[tokio::test]
async fn nobody_knows_how_much_of_an_album_is_out() {
    let setup = Setup::telegram(NEWS).await;
    let [image, other, _] = setup.upload_files().await;
    let files = [&*image, &*other];
    setup.fake.service().telegram.breaks_albums = true;
    let post = setup.publish_files("An album", &files, json!({})).await;
    assert_eq!(
        setup.error(&post, "unknown").await,
        format!(
            "Telegram refused this: Bad Request: Failed to send message #2 with the error message \"No\". The post may have arrived anyway. {LOOK}"
        )
    );
    assert_eq!(setup.sent_texts(), ["An album"]);
    setup.fake.service().telegram.breaks_albums = false;
    let one = json!({ "message_id": 1, "date": 1, "chat": { "id": NEWS, "type": "channel" } });
    let browser = setup.browser();
    let state = async || {
        let mut channel = browser.channel_data(&setup.channel).await;
        channel["state"].take()
    };
    for (reaction, state_after) in [
        (limit(1), "ready"),
        (problem(), "ready"),
        (Reaction::Lost, "ready"),
        (page(429), "ready"),
        // One message is missing.
        (done(json!([one])), "ready"),
        (done(one), "ready"),
        // The next post would only show the same again.
        (refusal(403, "Forbidden: No"), "reconnect"),
        (refusal(401, "Unauthorized"), "reconnect"),
    ] {
        setup.fake.take();
        setup.fake.next(ALBUM, reaction);
        let post = setup.publish_files("An album", &files, json!({})).await;
        setup.wait(&post, "unknown").await;
        assert_eq!(setup.fake.take(), [&CHECK[..], &[ALBUM]].concat());
        assert_eq!(state().await, state_after);
        browser.refresh_account(&setup.channel).await;
    }

    // What goes wrong before that is certain, and so is what never reached Telegram.
    let before = setup.sent().len();
    for reaction in [
        Reaction::Raw(413, String::new()),
        refusal(413, "Request Entity Too Large"),
    ] {
        setup.fake.next(ALBUM, reaction);
        let post = setup.publish_files("An album", &files, json!({})).await;
        assert_eq!(
            setup.error(&post, "failed").await,
            "Telegram refused this, because the files are too large."
        );
    }
    // The first one of a thread is not out either.
    let thread: [(&str, &[&str]); 2] = [("One", &[]), ("Two", &files)];
    for question in CHECK {
        for reaction in [problem(), limit(1), Reaction::Lost] {
            setup.fake.next(question, reaction);
            let post = setup.publish_all(&thread, json!({})).await;
            let delivery = setup.wait(&post, "published").await;
            assert_eq!(delivery["error"], Value::Null);
        }
    }
    assert_eq!(setup.sent().len(), before + 9 * 3);
    setup
        .fake
        .service()
        .telegram
        .members
        .insert(NEWS, member("left"));
    let post = setup.publish_files("An album", &files, json!({})).await;
    setup.wait(&post, "failed").await;
    assert_eq!(state().await, "reconnect");
}

#[tokio::test]
async fn a_group_that_does_not_take_videos_gets_none_of_the_post() {
    let setup = Setup::telegram(BAKERS).await;
    let [image, other, video] = setup.upload_files().await;
    setup.fake.service().telegram.chats[1]["permissions"] =
        json!({ "can_send_messages": true, "can_send_videos": false });
    for posts in [
        &[("An album", &[&*image, &*video][..])][..],
        &[("One", &[]), ("Two", &[&*video])],
    ] {
        let post = setup.publish_all(posts, json!({})).await;
        assert_eq!(
            setup.error(&post, "failed").await,
            "The members of this group may not send videos, so Telegram refuses posts with them. Make the bot @acme_bot an administrator, and then test the connection."
        );
    }
    assert_eq!(setup.sent(), []);
    // The rest works.
    let post = setup
        .publish_files("An album", &[&image, &other], json!({}))
        .await;
    setup.wait(&post, "published").await;
}

#[tokio::test]
async fn nothing_goes_out_for_an_account_that_was_removed() {
    // While Piggy asks for the rights of the bot. Nothing is sent, so a stop could not make it unclear either.
    let setup = Setup::telegram(NEWS).await;
    let [image, other, _] = setup.upload_files().await;
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(CHECK[2], Reaction::Wait(ready));
    let post = setup
        .publish_files("An album", &[&image, &other], json!({}))
        .await;
    setup.fake.until(CHECK[2]).await;
    setup.wait(&post, "pending").await;
    setup.browser().remove_account(&setup.channel).await;
    go_on.send(None).unwrap();
    let gone = "This channel is not connected any more.";
    assert_eq!(setup.error(&post, "failed").await, gone);
    assert_eq!(setup.sent(), []);

    // While the next post of a thread waits.
    let setup = Setup::telegram(NEWS).await;
    setup.fake.next(TEXT, works());
    setup.fake.next(TEXT, limit(2));
    let post = setup.publish_thread(&["One", "Two"]).await;
    while setup.fake.count(TEXT) < 2 {
        tokio::task::yield_now().await;
    }
    setup.browser().remove_account(&setup.channel).await;
    assert_eq!(
        setup.error(&post, "published").await,
        format!("The thread stopped after 1 of its 2 posts, and the rest is missing. {gone}")
    );
    assert_eq!(setup.sent_texts(), ["One"]);
}

#[tokio::test]
async fn the_last_look_at_the_account_comes_after_everything_else() {
    let setup = Setup::telegram(NEWS).await;
    let [image, ..] = setup.upload_files().await;
    let (login, mut submission) = setup.submission(&image).await;
    let client = setup.server.app.services.client(login);
    let gone = async { Err(Failure::refused("No")) };
    let failure = client.create(&submission, gone).await.err().unwrap();
    assert_eq!((&*failure.message, setup.fake.take()), ("No", vec![]));
    // The files are open by then, so it does not matter any more what happens to them.
    let file = submission.segments[0].media[0].local.path.clone();
    let delete = async {
        fs::remove_file(file).unwrap();
        Ok(())
    };
    assert!(client.create(&submission, delete).await.is_ok());
    assert_eq!(setup.sent()[0].files, [("image/png".to_owned(), PNG.len())]);
    // The next post of a thread can come too late too.
    setup.fake.take();
    submission.parts.push("1".into());
    submission.segments.push(Segment {
        text: "And look".into(),
        media: Vec::new(),
    });
    submission.until = unix_now();
    let late = client.create(&submission, async { Ok(()) }).await;
    let message = late.err().unwrap().message;
    assert_eq!(message, "It is too late for this now.");
    assert!(setup.fake.take().is_empty());
}

#[tokio::test]
async fn a_bot_that_loses_its_place_has_to_get_it_back() {
    let setup = Setup::telegram(NEWS).await;
    let (browser, telegram) = (setup.browser(), || setup.fake.service());
    telegram().telegram.members.insert(NEWS, member("left"));
    let post = setup.publish("Fresh bread", None).await;
    let problem = "Telegram refused this: Forbidden: bot is not a member of the channel chat. Let the bot write in the chat again, and then test the connection in the settings of Piggy.";
    assert_eq!(setup.error(&post, "failed").await, problem);
    let data = browser.channel_data(&setup.channel).await;
    assert_eq!(
        (&data["state"], &data["note"]),
        (&json!("reconnect"), &json!(problem))
    );

    let mut refreshed = browser.refresh_account(&setup.channel).await;
    assert_eq!(
        json_body(&mut refreshed).await["error"],
        "The bot @acme_bot may not publish in Acme News. Make it an administrator of the channel who can post messages."
    );
    telegram().telegram.members.insert(NEWS, administrator());
    let mut refreshed = browser.refresh_account(&setup.channel).await;
    assert_eq!(json_body(&mut refreshed).await["error"], Value::Null);
    assert_eq!(browser.channel_data(&setup.channel).await["state"], "ready");
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    setup.wait(&post, "published").await;

    // Somebody made a new token.
    setup.fake.next(TEXT, refusal(401, "Unauthorized"));
    let post = setup.publish("Fresh cake", None).await;
    let problem =
        "Telegram does not accept the bot token any more. Replace it in the settings of Piggy.";
    assert_eq!(setup.error(&post, "failed").await, problem);
    let channel = browser
        .connect_chat(&setup.fake, NEW_TOKEN, "@acmenews")
        .await;
    assert_eq!(channel, setup.channel);
    browser.retry(&post, "Fresh cake", &setup.channel).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.sent_texts(), ["Fresh bread", "Fresh cake"]);
}

/// <https://core.telegram.org/bots/api#responseparameters>
#[tokio::test]
async fn a_group_stays_the_same_channel_when_it_gets_another_id() {
    let setup = Setup::telegram(TEAM).await;
    let browser = setup.browser();
    let [image, other, _] = setup.upload_files().await;
    setup.fake.service().telegram.moved.insert(TEAM, BAKERS);
    let post = setup.publish_thread(&["Fresh bread", "And cake"]).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    assert_eq!(delivery["url"], "https://t.me/c/9876543210/1");
    // The channel has the new id from then on.
    assert_eq!(setup.fake.take(), [TEXT, TEXT, TEXT]);
    let data = browser.channel_data(&setup.channel).await;
    assert_eq!(data["name"], "The Bakers");
    let files = [&*image, &*other];
    let post = setup.publish_files("An album", &files, json!({})).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.take(), [&CHECK[..], &[ALBUM]].concat());
    assert!(setup.sent().iter().all(|message| message.chat == BAKERS));

    let mut refreshed = browser.refresh_account(&setup.channel).await;
    assert_eq!(json_body(&mut refreshed).await["error"], Value::Null);
    assert_eq!(browser.channel_data(&setup.channel).await["state"], "ready");
    let account = browser.accounts().await[0].take();
    assert_eq!(account["chat"], BAKERS.to_string());
    let replace = async |token: &str, chat: &Value| {
        let path = format!("/api/accounts/{}", setup.channel);
        let form = json!({ "network": "telegram", "token": token, "chat": chat });
        let mut response = browser.send(Method::PUT, &path, form.to_string()).await;
        json_body(&mut response).await
    };
    // People copy the link to a new post, or still have the id from before.
    let link = json!("https://t.me/c/9876543210/2");
    for chat in [&account["chat"], &link, &json!(TEAM.to_string())] {
        assert_eq!(replace(NEW_TOKEN, chat).await["channel"], setup.channel);
    }
    assert_eq!(
        replace(NEW_TOKEN, &json!("@acmenews")).await["error"],
        "This belongs to another account, Acme News (@acmenews). Nothing was changed."
    );
    // Another bot only knows the new id.
    let replaced = replace(OTHER_BOT, &account["chat"]).await;
    assert_eq!(replaced["channel"], setup.channel);
    let mut refreshed = browser.refresh_account(&setup.channel).await;
    assert_eq!(json_body(&mut refreshed).await["error"], Value::Null);
    // Also if the account is gone in the meantime.
    browser.remove_account(&setup.channel).await;
    let new = BAKERS.to_string();
    let channel = browser.connect_chat(&setup.fake, TOKEN, &new).await;
    assert_eq!(channel, setup.channel);
    let post = setup.publish("Fresh rolls", None).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.take(), [TEXT]);
}

#[tokio::test]
async fn piggy_notices_that_a_group_has_another_id() {
    let count = "POST getChatMemberCount";
    let small = [CHECK[0], CHECK[1], count, CHECK[2]];
    let moved = [CHECK[0], CHECK[1], count, CHECK[1], CHECK[2]];
    // Before an album goes out.
    let setup = Setup::telegram(TEAM).await;
    let [image, other, _] = setup.upload_files().await;
    let files = [&*image, &*other];
    let post = setup.publish_files("An album", &files, json!({})).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.take(), [&small[..], &[ALBUM]].concat());
    setup.fake.service().telegram.moved.insert(TEAM, BAKERS);
    let post = setup.publish_files("An album", &files, json!({})).await;
    setup.wait(&post, "published").await;
    let requests = [&moved[..], &CHECK[..], &[ALBUM]].concat();
    assert_eq!(setup.fake.take(), requests);

    for (token, chat) in [(NEW_TOKEN, BAKERS), (NEW_TOKEN, TEAM), (OTHER_BOT, BAKERS)] {
        // When the user tests the connection, or connects the group again by one of its ids, also with another bot.
        let setup = Setup::telegram(TEAM).await;
        let browser = setup.browser();
        setup.fake.service().telegram.moved.insert(TEAM, BAKERS);
        if chat == TEAM {
            let mut refreshed = browser.refresh_account(&setup.channel).await;
            assert_eq!(json_body(&mut refreshed).await["error"], Value::Null);
            assert_eq!(setup.fake.take(), moved);
        }
        let chat = chat.to_string();
        let channel = browser.connect_chat(&setup.fake, token, &chat).await;
        assert_eq!(channel, setup.channel);
        let post = setup.publish("Fresh bread", None).await;
        setup.wait(&post, "published").await;
        assert_eq!(setup.fake.take(), [TEXT]);
        assert_eq!(setup.sent()[0].chat, BAKERS);
    }

    // Without an answer, it could be the same group.
    let setup = Setup::telegram(TEAM).await;
    let browser = setup.browser();
    setup.fake.service().telegram.moved.insert(TEAM, BAKERS);
    setup.fake.next(count, problem());
    let response = browser.add_chat(TOKEN, &BAKERS.to_string()).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // A group that nobody knows is a new channel, and not the one of another group.
    setup.fake.service().telegram.moved.clear();
    let new = BAKERS.to_string();
    let channel = browser.connect_chat(&setup.fake, TOKEN, &new).await;
    assert_ne!(channel, setup.channel);
}

#[tokio::test]
async fn a_post_tells_what_its_chat_is_called_now() {
    let setup = Setup::telegram(NEWS).await;
    let renamed = json!({ "id": NEWS, "type": "channel", "title": "Acme", "username": "acme_inc" });
    setup.fake.service().telegram.chats[0] = renamed;
    let post = setup.publish("Fresh bread", None).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["url"], "https://t.me/acme_inc/1");
    let data = setup.browser().channel_data(&setup.channel).await;
    assert_eq!(
        (&data["name"], &data["handle"]),
        (&json!("Acme"), &json!("acme_inc"))
    );
}

#[tokio::test]
async fn a_post_for_later_goes_out_when_it_is_due() {
    let setup = Setup::telegram(NEWS).await;
    let post = setup.publish("Fresh bread", later()).await;
    setup.wait(&post, "pending").await;
    // Nobody can have it yet, so there is nothing to ask the user.
    let setup = setup.crash().await.start();
    assert_eq!(setup.wait(&post, "pending").await["error"], Value::Null);
    assert_eq!(setup.fake.take(), [""; 0]);
    setup.make_due().await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.sent_texts(), ["Fresh bread"]);

    // The database could be a backup from before this went out.
    let post = setup.publish("Fresh cake", later()).await;
    setup.wait(&post, "pending").await;
    let stopped = setup.crash().await;
    stopped.pass_time(-60).await;
    let setup = stopped.start();
    let delivery = setup.wait(&post, "unknown").await;
    assert_eq!(delivery["error"], MAY_BE_THERE);
    let browser = setup.browser();
    browser.resolve(&post, &setup.channel, false).await;
    browser.retry(&post, "Fresh cake", &setup.channel).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.sent_texts(), ["Fresh bread", "Fresh cake"]);
}

#[tokio::test]
async fn a_backup_publishes_nothing_twice() {
    let setup = Setup::telegram(NEWS).await;
    let backup = setup.server.back_up().await;
    let browser = setup.browser();
    let post = browser.draft("Fresh bread", &[&setup.channel]).await;
    let request = publish(&post, "Fresh bread", None, &[&setup.channel]);
    browser.push(request.clone()).await;
    setup.wait(&post, "published").await;

    // The browser got no answer to the request, and sends it again. That can take a while.
    let mut stopped = setup.crash().await;
    stopped.uptime = Duration::from_secs(320);
    let setup = stopped.restore(backup);
    let browser = setup.browser();
    let texts = [segment(&post, "Fresh bread")];
    browser.push(save(&post, &[], &texts)).await;
    let add = json!({
        "type": "save_channels", "post": post, "add": [&setup.channel], "remove": [],
    });
    browser.push(with_id(add)).await;
    let now = request["requested_at"].clone();
    let mut again = request;
    again["resent"] = json!(true);
    let body = json!({ "mutations": [again], "now": now }).to_string();
    browser.send(Method::POST, "/api/sync/push", body).await;
    assert_eq!(setup.error(&post, "unknown").await, MAY_BE_THERE);
    assert_eq!(setup.sent_texts(), ["Fresh bread"]);
}

/// The user had chosen another time, which only the browser still knows.
#[tokio::test]
async fn piggy_asks_about_a_post_that_a_restored_server_sent() {
    let setup = Setup::telegram(NEWS).await;
    let browser = setup.browser();
    let post = setup.publish("Fresh bread", later()).await;
    let backup = setup.server.back_up().await;
    browser.unschedule(&post, &setup.channel).await;
    let request = publish(&post, "Fresh bread", later(), &[&setup.channel]);
    browser.push(request.clone()).await;
    let (id, newer) = browser.rows("delivery").await.remove(0);
    drop(browser);

    let setup = setup.crash().await.restore(backup);
    setup.fake.next(TEXT, Reaction::Lost);
    setup.make_due().await;
    setup.wait(&post, "unknown").await;
    let browser = setup.browser();
    browser.restore(&id, newer, 0).await;
    let is_asked =
        |delivery: &Value| delivery["request"] == request["id"] && delivery["state"] == "unknown";
    let delivery = browser.wait_until(&post, &setup.channel, is_asked).await;
    assert_eq!(delivery["error"], MAY_BE_THERE);
    assert_eq!(setup.sent_texts(), ["Fresh bread"]);
}

#[tokio::test]
async fn a_post_from_a_device_that_was_offline_goes_out() {
    let setup = Setup::telegram(NEWS).await;
    // The database could be a backup, so what is from before the start may be there already.
    let mut stopped = setup.crash().await;
    stopped.uptime = Duration::from_secs(900);
    let setup = stopped.start();
    let browser = setup.browser();
    // The clock of the device is wrong, but that does not matter unless it was changed in the meantime. The margin is for
    // a bit of that and a slow request together.
    for (requested_at, now, state) in [
        (5_000, 5_000, "published"),
        (5_000, 5_200, "published"),
        (5_000, 5_290, "published"),
        (5_000, 5_310, "unknown"),
        (5_000, 5_700, "unknown"),
        (5_001, 5_000, "unknown"),
    ] {
        let post = browser.draft("Fresh bread", &[&setup.channel]).await;
        let mut request = publish(&post, "Fresh bread", None, &[&setup.channel]);
        request["resent"] = json!(true);
        request["requested_at"] = (requested_at * 1000).into();
        let body = json!({ "mutations": [request], "now": now * 1000 }).to_string();
        browser.send(Method::POST, "/api/sync/push", body).await;
        let error = match state {
            "published" => Value::Null,
            _ => json!(MAY_BE_THERE),
        };
        assert_eq!(setup.error(&post, state).await, error, "{now}");
    }
}

/// A phone got no answer when it scheduled a post, and then a backup was restored.
#[tokio::test]
async fn a_schedule_without_an_answer_never_goes_out_by_itself() {
    let setup = Setup::telegram(NEWS).await;
    let browser = setup.browser();
    // A laptop has taken it back since. The clock of the phone is fast, so its request looks like the later one.
    for state in ["unknown", "pending"] {
        let post = browser.draft("Fresh bread", &[&setup.channel]).await;
        let request = publish(&post, "Fresh bread", later(), &[&setup.channel]);
        let mut canceled = sent(&request, 0);
        canceled["state"] = json!("canceled");
        canceled["key"] = request["id"].clone();
        browser.restore(&id(), canceled, 0).await;
        let mut lost = sent(&request, 30);
        lost["state"] = json!(state);
        browser.restore(&id(), lost, 30).await;
        assert_eq!(setup.error(&post, "canceled").await, Value::Null);
    }
    // The server had refused it, because the text was changed on the laptop.
    let post = browser.draft("Fresh rolls", &[&setup.channel]).await;
    let request = publish(&post, "Fresh bread", later(), &[&setup.channel]);
    browser.restore(&id(), sent(&request, 0), 0).await;
    let is_asked = |delivery: &Value| delivery["error"] == MAY_BE_THERE;
    let delivery = browser.wait_until(&post, &setup.channel, is_asked).await;
    assert_eq!(delivery["state"], "unknown");
    assert_eq!(setup.sent(), []);
}

#[tokio::test]
async fn a_bot_token_never_leaves_the_server_again() {
    let (log, _guard) = capture_log();
    tracing::info!("the log works");
    let setup = Setup::telegram(NEWS).await;
    let browser = setup.browser();
    let fake = &setup.fake;
    let mut answers = Vec::new();
    // A server that repeats the token in its answers. JSON can have every character in two forms.
    let talkative = |status: u16| {
        let reason = format!("The token {TOKEN} is wrong");
        let error = json!({ "ok": false, "error_code": status, "description": reason });
        Reaction::Answer(status, &[], error)
    };
    let escaped = |status: u16| {
        let token = TOKEN.replace(':', r"\u003a");
        let error = format!(
            r#"{{"ok":false,"error_code":{status},"description":"The token {token} is wrong"}}"#
        );
        Reaction::Raw(status, error)
    };
    let elsewhere: &'static [_] = Vec::leak(vec![(
        "location",
        &*String::leak(format!("https://example.com/bot{TOKEN}/getMe")),
    )]);
    for status in [200, 302, 400, 401, 403, 409, 429, 500] {
        for name in ["POST getMe", "POST getChat", "POST getChatMember"] {
            let reaction = match (status, name) {
                (302, "POST getMe") => Reaction::Answer(302, elsewhere, json!({})),
                _ => talkative(status),
            };
            fake.next(name, reaction);
            answers.push(browser.add_chat(TOKEN, "@acmenews").await);
            fake.next(name, escaped(status));
            answers.push(browser.refresh_account(&setup.channel).await);
        }
        fake.next("POST getUpdates", talkative(status));
        answers.push(browser.find_chats(TOKEN).await);
    }
    for path in ["/api/accounts", "/api/accounts/telegram/chats"] {
        let wrong = json!({ "network": "telegram", "chat": [], "token": [TOKEN] }).to_string();
        answers.push(browser.send(Method::POST, path, wrong).await);
    }
    for reaction in [
        talkative(400),
        talkative(401),
        talkative(403),
        escaped(403),
        escaped(400),
        talkative(500),
        Reaction::Lost,
    ] {
        browser.connect_chat(fake, TOKEN, "@acmenews").await;
        fake.next(TEXT, reaction);
        let post = setup.publish("Look", None).await;
        browser.outcome(&post, &setup.channel).await;
    }
    for path in ["/api/accounts", "/api/sync/pull?since=0"] {
        answers.push(browser.send(Method::GET, path, Body::empty()).await);
    }
    // Nobody listens there.
    let server = Server::new();
    let nowhere = Browser::first(&server).await;
    let mut lost = nowhere.add_chat(TOKEN, "@acmenews").await;
    assert_eq!(
        json_body(&mut lost).await["error"],
        "Telegram cannot be reached at the moment."
    );
    for mut answer in answers {
        let body = String::from_utf8(read_body(&mut answer).await.to_vec()).unwrap();
        assert!(!body.contains(KEY), "{body}");
        assert!(!format!("{:?}", answer.headers()).contains(KEY));
    }
    let log = String::from_utf8(lock(&log).clone()).unwrap();
    assert!(log.contains("the log works"));
    assert!(!log.contains(KEY), "{log}");
    // It is the secret part of the token.
    assert!(TOKEN.contains(KEY) && NEW_TOKEN.contains(KEY));
}
