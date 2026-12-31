//! Channels of a server that Piggy publishes to through a bot. Discord is a fake one here.

use tokio::sync::oneshot;

use super::{
    connections::capture_log,
    direct::Setup,
    discord::{
        ACME, ALL, ANNOUNCEMENTS, ATTACH, FORUM, HISTORY, Message, NEW_TOKEN, NEWS, OTHER_BOT,
        PUBLIC, SECRET, SEND, TEAM, TOKEN, VIEW, id_at,
    },
    fake::{Fake, KEY, Reaction, works},
    media::{MP4, PNG, upload},
    publishing::{later, publish},
    sync::{Browser, id, save, segment},
    *,
};
use crate::{auth::lock, services::Failure, time::unix_now};

const POST: &str = "POST /channels/200/messages";
const LIST: &str = "GET /channels/200/messages";
/// Whether a message is there. Its id follows.
const LOOK: &str = "GET /channels/200/messages/";
const RIGHTS: &str = "GET /channels/200/permissions/member/900";
/// What Piggy asks before it connects a channel.
const CHECK: [&str; 5] = [
    "GET /users/@me",
    "GET /channels/200",
    RIGHTS,
    "GET /guilds/100",
    "GET /guilds/100/channels",
];
const NOT_THERE: &str =
    "The post is not on Discord, so it was not published. You can publish it again.";
const HAD_ARRIVED: &str =
    "The post had arrived at Discord the first time, so it was not sent again.";
const NOT_VISIBLE: &str = "The bot cannot see this channel on Discord. Check that the channel is still there, and that the bot is on its server. A private channel has to let the bot in, too.";
/// What follows if the channel is connected already.
const THEN_TEST: &str = " Then test the connection in the settings of Piggy.";
const NO_FILES: &str = "The bot may not attach files in this channel on Discord, so posts with images or videos cannot go out. Allow “Attach Files” in the settings of the channel, and then test the connection.";
const LOST: &str = "The connection to Discord was interrupted.";
const SIMILAR: &str = "Discord has a post with this text or at this time, but Piggy cannot tell whether it is this one. Look on Discord, and then say here what you found.";

fn link(channel: &str) -> String {
    format!("https://discord.com/channels/{ACME}/{channel}")
}

fn needs(rights: &str) -> String {
    format!(
        "The bot needs more permissions in this channel on Discord: {rights}. Allow them in the settings of the channel."
    )
}

impl Browser<'_> {
    async fn add_channel(&self, token: &str, link: &str) -> Response<Body> {
        let body = json!({ "network": "discord", "token": token, "link": link });
        self.send(Method::POST, "/api/accounts", body.to_string())
            .await
    }

    /// Connects a channel of the fake Discord, and returns its id in Piggy.
    async fn connect_channel(&self, fake: &Fake, token: &str, channel: &str) -> String {
        let mut response = self.add_channel(token, &link(channel)).await;
        let account = json_body(&mut response).await;
        assert_eq!(response.status(), StatusCode::OK, "{account}");
        fake.take();
        account["channel"].as_str().unwrap().to_owned()
    }

    async fn find_channels(&self, token: &str) -> Response<Body> {
        let body = json!({ "token": token }).to_string();
        self.send(Method::POST, "/api/accounts/discord/channels", body)
            .await
    }

    async fn error_after_refresh(&self, channel: &str) -> Value {
        json_body(&mut self.refresh_account(channel).await).await["error"].take()
    }
}

impl Setup {
    /// A server that publishes to a channel of the fake Discord.
    async fn discord() -> Self {
        Self::connect(
            |_| (),
            async |browser: &Browser<'_>, fake: &Fake| {
                browser.connect_channel(fake, TOKEN, NEWS).await
            },
        )
        .await
    }

    fn messages(&self) -> Vec<Message> {
        self.fake.service().discord.messages.clone()
    }

    fn message_texts(&self) -> Vec<String> {
        let messages = self.messages().into_iter();
        messages.map(|message| message.text).collect()
    }

    /// The question whether a message is there.
    fn look_at(&self, index: usize) -> String {
        format!("{LOOK}{}", self.messages()[index].id)
    }

    /// Waits until Piggy has tried in vain to find out whether a post is there.
    async fn could_not_look(&self, post: &str, reason: &str) {
        let is_so = |delivery: &Value| {
            let error = delivery["error"].as_str().unwrap_or_default();
            error.contains("could not look for it") && error.contains(reason)
        };
        let browser = self.browser();
        let delivery = browser.wait_until(post, &self.channel, is_so).await;
        assert_eq!(delivery["state"], "unknown");
    }

    fn allow(&self, rights: u64) {
        self.fake.service().discord.rights.insert(NEWS, rights);
    }

    /// The last post that Discord got with files: its JSON, and everything else.
    fn last_form(&self) -> (Value, String) {
        let service = self.fake.service();
        let mut requests = service.requests.iter().rev();
        let request = requests.find(|request| request.name == POST).unwrap();
        let body = String::from_utf8_lossy(&request.body).into_owned();
        let (head, rest) = body.split_once("\r\n\r\n").unwrap();
        assert!(head.contains("name=\"payload_json\""));
        assert!(head.to_lowercase().contains("application/json"));
        let (json, rest) = rest.split_once("\r\n").unwrap();
        (serde_json::from_str(json).unwrap(), rest.to_owned())
    }
}

fn answer(status: u16, json: Value) -> Reaction {
    Reaction::Answer(status, &[], json)
}

fn problem() -> Reaction {
    answer(
        503,
        json!({ "message": "503: Service Unavailable", "code": 0 }),
    )
}

fn refusal(status: u16, code: u32, reason: &str) -> Reaction {
    answer(status, json!({ "message": reason, "code": code }))
}

/// Discord takes the next message after some seconds.
fn limit(seconds: f64) -> Reaction {
    let reason = "You are being rate limited.";
    answer(
        429,
        json!({ "message": reason, "retry_after": seconds, "global": false }),
    )
}

/// What a web server in front of Discord says.
fn page(status: u16) -> Reaction {
    Reaction::Raw(status, "<html>Sorry</html>".into())
}

#[tokio::test]
async fn a_channel_of_a_server_is_connected() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    // People copy the link to a message.
    let message = format!(" {}/12 ", link(NEWS));
    let mut response = browser.add_channel(&format!(" {TOKEN}\n"), &message).await;
    let account = json_body(&mut response).await;
    let channel = account["channel"].as_str().unwrap();
    assert_eq!(
        account,
        json!({
            "channel": channel, "network": "discord", "link": link(NEWS),
            "checked_at": account["checked_at"], "error": null,
        })
    );
    {
        let service = fake.service();
        for request in &service.requests {
            let agent = request.headers["user-agent"].to_str().unwrap();
            assert!(agent.starts_with("DiscordBot (https://example.com/piggy, "));
            assert_eq!(request.headers["authorization"], format!("Bot {TOKEN}"));
        }
    }
    assert_eq!(fake.take(), CHECK);
    assert_eq!(
        browser.channel_data(channel).await,
        json!({
            "service": "direct", "platform": "discord", "name": "Acme #news",
            "handle": "Piggy", "kind": null, "state": "ready", "note": null,
            "text_limit": null, "reminders": "never", "default_reminder": false, "slots": null,
            "boards": null, "schema": null, "tools": [], "defaults": {},
        })
    );

    // Names can change, but not ids.
    fake.service().discord.servers[0]["name"] = json!("Acme Inc");
    fake.service().discord.channels[1]["name"] = json!("latest");
    fake.service().discord.names[0] = "Pig";
    assert_eq!(browser.error_after_refresh(channel).await, Value::Null);
    let data = browser.channel_data(channel).await;
    assert_eq!(
        (&data["name"], &data["handle"]),
        (&json!("Acme Inc #latest"), &json!("Pig"))
    );
    assert_eq!(
        browser.connect_channel(&fake, NEW_TOKEN, NEWS).await,
        channel
    );

    // Each of these has other posts, and what waits for one must not go out through another.
    let second = browser.connect_channel(&fake, TOKEN, ANNOUNCEMENTS).await;
    let other_bot = browser.connect_channel(&fake, OTHER_BOT, NEWS).await;
    assert_eq!(browser.accounts().await.as_array().unwrap().len(), 3);
    assert!(second != channel && other_bot != channel && second != other_bot);
    let path = format!("/api/accounts/{channel}");
    for (token, id, whose) in [
        (TOKEN, ANNOUNCEMENTS, "Acme Inc #announcements (@Pig)"),
        (OTHER_BOT, NEWS, "Acme Inc #latest (@Otter)"),
    ] {
        let form = json!({ "network": "discord", "token": token, "link": link(id) });
        let response = browser.send(Method::PUT, &path, form.to_string()).await;
        assert_eq!(
            error(response).await,
            format!("This belongs to another account, {whose}. Nothing was changed.")
        );
    }
}

#[tokio::test]
async fn a_bot_that_cannot_write_and_read_is_not_connected() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    let no_channel = "Enter the link to the channel. In Discord, right-click the channel and choose “Copy Link”. It looks like https://discord.com/channels/123/456.";
    let wrong = "Discord does not accept this bot token. Copy it again from the page of the bot. Discord shows it only once, so you may have to reset it there.";
    let other = "This is not a text or announcement channel of a server, and Piggy publishes only to those.";
    for (token, link, problem) in [
        ("  ", link(NEWS), "Enter the token of the bot."),
        ("wrong", link(NEWS), wrong),
        (
            "a\nb",
            link(NEWS),
            "This is not an API key or access token.",
        ),
        (TOKEN, "#news".into(), no_channel),
        (TOKEN, "https://example.com/channels/1/2".into(), no_channel),
        (TOKEN, link("999"), NOT_VISIBLE),
        (TOKEN, link(SECRET), NOT_VISIBLE),
        (TOKEN, link(FORUM), other),
        (TOKEN, "https://discord.com/channels/@me/300".into(), other),
    ] {
        let response = browser.add_channel(token, &link).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error(response).await, problem, "{token} {link}");
    }
    for (rights, missing) in [
        (VIEW, "Send Messages, Read Message History"),
        (VIEW | SEND, "Read Message History"),
        (VIEW | HISTORY | ATTACH, "Send Messages"),
    ] {
        fake.service().discord.rights.insert(NEWS, rights);
        let response = browser.add_channel(TOKEN, NEWS).await;
        assert_eq!(error(response).await, needs(missing));
    }
    assert_eq!(browser.accounts().await, json!([]));

    // This is enough for a post without files, and an administrator may do everything.
    for (rights, note) in [
        (VIEW | SEND | HISTORY, json!(NO_FILES)),
        (1 << 3, Value::Null),
    ] {
        fake.service().discord.rights.insert(NEWS, rights);
        let channel = browser.connect_channel(&fake, TOKEN, NEWS).await;
        assert_eq!(browser.channel_data(&channel).await["note"], note);
    }
}

#[tokio::test]
async fn piggy_finds_the_channels_of_a_bot() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    let mut found = browser.find_channels(&format!(" {TOKEN} ")).await;
    // It can write into the first two only, and it does not see one of the others.
    assert_eq!(
        json_body(&mut found).await,
        json!({
            "channels": [
                { "link": link(NEWS), "name": "#news", "server": "Acme" },
                { "link": link(ANNOUNCEMENTS), "name": "#announcements", "server": "Acme" },
            ],
            "is_all": true,
            "invitation":
                "https://discord.com/oauth2/authorize?client_id=8900&scope=bot&permissions=117760",
        })
    );

    let servers = (0..21).map(|index| json!({ "id": index.to_string(), "name": "Many" }));
    fake.service().discord.servers = servers.collect();
    fake.take();
    let found = json_body(&mut browser.find_channels(TOKEN).await).await;
    assert_eq!(
        (&found["is_all"], &found["channels"]),
        (&json!(false), &json!([]))
    );
    assert_eq!(fake.take().len(), 22);

    let wrong = browser.find_channels("wrong").await;
    assert_eq!(wrong.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        error(wrong).await,
        "Discord does not accept this bot token. Copy it again from the page of the bot. Discord shows it only once, so you may have to reset it there."
    );
}

#[tokio::test]
async fn channels_with_the_same_name_can_be_told_apart() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    // The categories of the two channels, and what Piggy finds then.
    for (announcements, news, expected) in [
        (
            json!(PUBLIC),
            json!(TEAM),
            [(ANNOUNCEMENTS, "#news (Public)"), (NEWS, "#news (Team)")],
        ),
        (
            json!(PUBLIC),
            Value::Null,
            [(NEWS, "#news (200)"), (ANNOUNCEMENTS, "#news (Public)")],
        ),
        (
            json!(TEAM),
            json!(TEAM),
            [(NEWS, "#news (200)"), (ANNOUNCEMENTS, "#news (201)")],
        ),
    ] {
        {
            let channels = &mut fake.service().discord.channels;
            channels[0]["name"] = json!("news");
            channels[0]["parent_id"] = announcements;
            channels[1]["parent_id"] = news;
        }
        let mut found = json_body(&mut browser.find_channels(TOKEN).await).await;
        assert_eq!(
            found["channels"].take(),
            json!(
                expected.map(|(id, name)| {
                    json!({ "link": link(id), "name": name, "server": "Acme" })
                })
            )
        );
        for (id, name) in expected {
            let channel = browser.connect_channel(&fake, TOKEN, id).await;
            let data = browser.channel_data(&channel).await;
            assert_eq!(data["name"], format!("Acme {name}"));
        }
    }
}

#[tokio::test]
async fn a_text_goes_out_with_its_settings() {
    let setup = Setup::discord().await;
    let text = "Fresh *bread* for @everyone https://acme.example";
    let post = setup.publish(text, None).await;
    let delivery = setup.wait(&post, "published").await;
    let id = setup.messages()[0].id.clone();
    assert_eq!(delivery["error"], Value::Null);
    assert_eq!(delivery["url"], format!("{}/{id}", link(NEWS)));
    assert_eq!(delivery["parts"], json!([id]));
    assert!((unix_now() - delivery["published_at"].as_i64().unwrap()).abs() < 5);
    let body = setup.fake.last(POST);
    assert_eq!(
        body,
        json!({
            "content": text, "nonce": body["nonce"], "enforce_nonce": true, "flags": 0,
            "allowed_mentions": { "parse": [] },
        })
    );
    // Nothing is left to ask.
    assert_eq!(setup.fake.take(), [RIGHTS, POST, &setup.look_at(0)]);

    for (name, flags) in [
        ("disable_link_preview", 1 << 2),
        ("disable_notification", 1 << 12),
        ("has_spoiler", 0),
    ] {
        let settings = json!({ name: true });
        let post = setup.publish_files("Fresh cake", &[], settings).await;
        setup.wait(&post, "published").await;
        assert_eq!(setup.fake.last(POST)["flags"], flags, "{name}");
    }
}

#[tokio::test]
async fn images_and_videos_go_out_together_with_the_text() {
    let setup = Setup::discord().await;
    let [image, _, video] = setup.upload_files().await;
    let png = (format!("{image}.png"), "image/png".to_owned(), PNG.len());
    let mp4 = (format!("{video}.mp4"), "video/mp4".to_owned(), MP4.len());
    let settings = json!({ "has_spoiler": true, "disable_notification": true });
    let files = [&*image, &*video];
    let post = setup.publish_files("Look", &files, settings).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    let (json, body) = setup.last_form();
    assert_eq!(
        json,
        json!({
            "content": "Look", "nonce": json["nonce"], "enforce_nonce": true, "flags": 1 << 12,
            "allowed_mentions": { "parse": [] },
            "attachments": [
                { "id": 0, "filename": format!("{image}.png"), "is_spoiler": true },
                { "id": 1, "filename": format!("{video}.mp4"), "is_spoiler": true },
            ],
        })
    );
    for (index, name) in [format!("{image}.png"), format!("{video}.mp4")]
        .iter()
        .enumerate()
    {
        assert!(body.contains(&format!("name=\"files[{index}]\"; filename=\"{name}\"")));
    }
    assert_eq!(setup.fake.take(), [RIGHTS, POST, &setup.look_at(0)]);
    assert_eq!(setup.messages()[0].files, [png.clone(), mp4]);

    // With a description.
    let browser = setup.browser();
    let channels = [&*setup.channel];
    let (post, request) = browser.draft_with(&image, "A loaf", &channels).await;
    browser.push(request).await;
    setup.wait(&post, "published").await;
    assert_eq!(
        setup.last_form().0["attachments"],
        json!([{ "id": 0, "filename": format!("{image}.png"), "description": "A loaf" }])
    );
    assert_eq!(setup.messages()[1].files, [png]);
}

#[tokio::test]
async fn a_thread_is_a_chain_of_answers() {
    let setup = Setup::discord().await;
    let post = setup.publish_thread(&["One", "Two", "Three"]).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    let messages = setup.messages();
    let ids: Vec<&String> = messages.iter().map(|one| &one.id).collect();
    assert_eq!(delivery["parts"], json!(ids));
    assert_eq!(delivery["url"], format!("{}/{}", link(NEWS), ids[0]));
    let chain: Vec<_> = messages.iter().map(|one| one.reply_to.as_ref()).collect();
    assert_eq!(chain, [None, Some(ids[0]), Some(ids[1])]);
    // An answer must not notify the author of the one before either.
    let body = setup.fake.last(POST);
    assert_eq!(body["allowed_mentions"], json!({ "parse": [] }));
    assert_eq!(
        body["message_reference"],
        json!({ "message_id": messages[1].id })
    );
    let [first, second, third] = [0, 1, 2].map(|index| setup.look_at(index));
    assert_eq!(
        setup.fake.take(),
        [RIGHTS, POST, &first, POST, &second, POST, &third]
    );

    // Somebody deletes the first one before the second one is there.
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(POST, works());
    setup.fake.next(POST, Reaction::Wait(ready));
    let post = setup.publish_thread(&["Four", "Five"]).await;
    while setup.fake.count(POST) < 2 {
        tokio::task::yield_now().await;
    }
    setup.fake.service().discord.messages.clear();
    go_on.send(None).unwrap();
    assert_eq!(
        setup.error(&post, "published").await,
        "The thread stopped after 1 of its 2 posts, and the rest is missing. Discord refused this: Invalid Form Body. Unknown message."
    );
}

/// Discord knows a post by its author and its nonce, and one `publish` has the same key for all channels.
#[tokio::test]
async fn a_bot_can_write_the_same_into_two_channels() {
    let setup = Setup::discord().await;
    let browser = setup.browser();
    let fake = &setup.fake;
    let second = browser.connect_channel(fake, TOKEN, ANNOUNCEMENTS).await;
    let other_bot = browser.connect_channel(fake, OTHER_BOT, NEWS).await;
    let channels = [&*setup.channel, &*second, &*other_bot];
    let post = browser.draft("Fresh bread", &channels).await;
    browser
        .push(publish(&post, "Fresh bread", None, &channels))
        .await;
    let mut urls = Vec::new();
    for channel in channels {
        let mut delivery = browser.wait(&post, channel, "published").await;
        assert_eq!(delivery["error"], Value::Null);
        urls.push(delivery["url"].take());
    }
    let mut sent: Vec<_> = setup
        .messages()
        .into_iter()
        .map(|message| (message.channel, message.author, message.text))
        .collect();
    sent.sort();
    let expected = [(NEWS, "900"), (NEWS, "901"), (ANNOUNCEMENTS, "900")];
    let expected = expected.map(|(channel, author)| {
        let [channel, author, text] = [channel, author, "Fresh bread"].map(str::to_owned);
        (channel, author, text)
    });
    assert_eq!(sent, expected);
    assert!(urls[1].as_str().unwrap().starts_with(&link(ANNOUNCEMENTS)));
}

#[tokio::test]
async fn a_post_that_arrived_without_an_answer_is_found() {
    let setup = Setup::discord().await;
    // Others that it could be mixed up with: an older one, one of a person, and one of another bot.
    {
        let discord = &mut setup.fake.service().discord;
        discord.add("900", "Fresh bread", -60 * 48);
        discord.add("77", "Fresh bread", 0);
        discord.add("901", "Fresh bread", 0);
    }
    setup.fake.next(POST, Reaction::Lost);
    let post = setup.publish("Fresh  bread\n", None).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    let id = &setup.messages()[3].id;
    assert_eq!(delivery["remote_id"], *id);
    assert_eq!(delivery["url"], format!("{}/{id}", link(NEWS)));
    assert_eq!(setup.fake.take(), [RIGHTS, POST, LIST]);

    // The rest of a thread is not published after that, but everything that is there is known.
    setup.fake.next(POST, works());
    setup.fake.next(POST, Reaction::Lost);
    let post = setup.publish_thread(&["One", "Two", "Three"]).await;
    let is_found = |delivery: &Value| {
        delivery["state"] == "published"
            && delivery["check_at"].is_null()
            && delivery["parts"].as_array().unwrap().len() == 2
    };
    let browser = setup.browser();
    let delivery = browser.wait_until(&post, &setup.channel, is_found).await;
    assert_eq!(
        delivery["error"],
        "The thread stopped after 2 of its 3 posts, and the rest is missing."
    );
    // With files, too.
    let [image, ..] = setup.upload_files().await;
    setup.fake.next(POST, Reaction::Lost);
    let post = setup.publish_files("Look", &[&image], json!({})).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
}

/// Only Discord itself knows that it did nothing, and then it says why.
#[tokio::test]
async fn an_answer_that_explains_nothing_is_unclear() {
    let message = |channel| json!({ "id": id_at(unix_now(), 9), "type": 0, "channel_id": channel, "author": { "id": "900" } });
    for (index, reaction) in [
        problem(),
        page(502),
        page(200),
        page(302),
        page(400),
        page(401),
        page(403),
        page(404),
        page(429),
        answer(200, json!({})),
        answer(200, message(ANNOUNCEMENTS)),
        answer(400, json!({ "message": "No" })),
        answer(403, json!({ "code": 50013 })),
        answer(429, json!({ "message": "No" })),
        answer(429, json!({ "retry_after": 1 })),
    ]
    .into_iter()
    .enumerate()
    {
        let setup = Setup::discord().await;
        let browser = setup.browser();
        // So it is not looked for yet.
        setup.fake.next(LIST, problem());
        setup.fake.next(POST, reaction);
        let post = setup.publish("Fresh bread", None).await;
        setup.could_not_look(&post, "").await;
        // The account still works.
        let channel = browser.channel_data(&setup.channel).await;
        assert_eq!(channel["state"], "ready", "{index}");
        browser.check().await;
        assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
        browser.retry(&post, "Fresh bread", &setup.channel).await;
        setup.wait(&post, "published").await;
        assert_eq!(setup.message_texts(), ["Fresh bread"]);
    }
}

#[tokio::test]
async fn a_refusal_that_discord_explains_is_clear() {
    let setup = Setup::discord().await;
    let browser = setup.browser();
    let too_large = "Discord refused this, because the files are too large.";
    let invalid = json!({
        "message": "Invalid Form Body", "code": 50035,
        "errors": { "embeds": { "0": { "_errors": [{ "code": "A", "message": "No." }] } } },
    });
    for (reaction, reason) in [
        (
            refusal(400, 200000, "Message was blocked by automatic moderation."),
            "Discord refused this: Message was blocked by automatic moderation.",
        ),
        (
            answer(400, invalid),
            "Discord refused this: Invalid Form Body. No.",
        ),
        // Cloudflare is in front of Discord, and answers like it.
        (
            refusal(403, 40333, "internal network error"),
            "Discord refused this: internal network error.",
        ),
        (refusal(413, 40005, "Request entity too large"), too_large),
        (page(413), too_large),
    ] {
        setup.fake.take();
        setup.fake.next(POST, reaction);
        let post = setup.publish("Fresh bread", None).await;
        assert_eq!(setup.error(&post, "failed").await, reason);
        assert_eq!(setup.fake.take(), [RIGHTS, POST]);
        // Nobody has to look for it before the next try.
        browser.retry(&post, "Fresh bread", &setup.channel).await;
        setup.wait(&post, "published").await;
        assert_eq!(setup.fake.count(POST), 1);
        assert_eq!(setup.fake.count(LIST), setup.fake.count(LOOK));
    }
    assert_eq!(setup.messages().len(), 5);
    let channel = browser.channel_data(&setup.channel).await;
    assert_eq!(channel["state"], "ready");
}

#[tokio::test]
async fn a_retry_never_publishes_twice() {
    let setup = Setup::discord().await;
    let browser = setup.browser();
    setup.fake.next(POST, problem());
    let post = setup.publish("Fresh bread", None).await;
    assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
    // It arrives late, after Piggy looked for it.
    setup.fake.service().discord.add("900", "Fresh bread", 0);
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], HAD_ARRIVED);
    assert_eq!(delivery["remote_id"], setup.messages()[0].id);
    assert_eq!(setup.fake.count(POST), 1);

    // It is so late that Piggy does not see it before the next try either, but Discord knows the nonce.
    setup.fake.next(POST, Reaction::Lost);
    // One look after the first try, and one before the next.
    for _ in 0..2 {
        setup.fake.next(LIST, answer(200, json!([])));
    }
    let post = setup.publish("Fresh cake", None).await;
    assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
    browser.retry(&post, "Fresh cake", &setup.channel).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["remote_id"], setup.messages()[1].id);
    assert_eq!(setup.message_texts(), ["Fresh bread", "Fresh cake"]);
}

/// The first attempt arrived after all, and the user has changed the text since.
#[tokio::test]
async fn what_is_shown_is_what_is_online() {
    for has_arrived in [true, false] {
        let setup = Setup::discord().await;
        let browser = setup.browser();
        setup.fake.next(POST, problem());
        let post = setup.publish("Fresh bread", None).await;
        setup.wait(&post, "failed").await;
        if has_arrived {
            setup.fake.service().discord.add("900", "Fresh bread", 0);
        }
        let (old, new) = (segment(&post, "Fresh bread"), segment(&post, "Fresh cake"));
        browser.push(save(&post, &[old], &[new])).await;
        let mut retry = publish(&post, "Fresh cake", None, &[&setup.channel]);
        let written = json!(["Fresh cake"]);
        retry["deliveries"][0]["texts_with_names"] = written.clone();
        browser.push(retry).await;
        let delivery = setup.wait(&post, "published").await;
        // Nobody knows any more what the user wrote for the first one.
        let (text, written) = if has_arrived {
            ("Fresh bread", Value::Null)
        } else {
            ("Fresh cake", written)
        };
        assert_eq!(delivery["texts_with_names"], written);
        assert_eq!(delivery["content"]["segments"][0]["text"], text);
        assert_eq!(setup.message_texts(), [text]);
        assert_eq!(delivery["remote_id"], setup.messages()[0].id);
        let error = if has_arrived {
            json!(HAD_ARRIVED)
        } else {
            Value::Null
        };
        assert_eq!(delivery["error"], error);
    }
}

#[tokio::test]
async fn a_message_that_was_deleted_since_is_not_shown_as_published() {
    let setup = Setup::discord().await;
    let browser = setup.browser();
    setup.fake.next(POST, Reaction::Lost);
    setup.fake.next(LIST, answer(200, json!([])));
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "failed").await;
    // Somebody deletes it. Discord still knows its nonce.
    setup.fake.service().discord.messages.clear();
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    assert_eq!(
        setup.error(&post, "failed").await,
        "Discord published this, but the message is not there any more, because somebody or another bot has deleted it. Change it, or publish it again in some minutes."
    );
    setup.fake.service().discord.nonces.clear();
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.message_texts(), ["Fresh bread"]);
}

#[tokio::test]
async fn piggy_makes_sure_that_a_message_is_there() {
    let unknown = || refusal(404, 10008, "Unknown Message");
    let no_access = || refusal(403, 50001, "Missing Access");
    let no_channel = || refusal(404, 10003, "Unknown Channel");
    for answers in [
        [problem(), problem()],
        [limit(39.2), limit(39.2)],
        [no_access(), no_access()],
        [no_channel(), no_channel()],
        [page(404), page(404)],
        [page(200), page(200)],
        [Reaction::Lost, Reaction::Lost],
        // Only one of them says that somebody has deleted it.
        [problem(), unknown()],
        [unknown(), problem()],
    ] {
        let setup = Setup::discord().await;
        for reaction in answers {
            setup.fake.next(LOOK, reaction);
        }
        // So it is not looked for yet.
        setup.fake.next(LIST, page(502));
        let post = setup.publish("Fresh bread", None).await;
        setup.could_not_look(&post, "").await;
        setup.browser().check().await;
        let delivery = setup.wait(&post, "published").await;
        assert_eq!(delivery["error"], Value::Null);
        assert_eq!(setup.fake.count(POST), 1);
    }

    // Discord can need a moment.
    let setup = Setup::discord().await;
    for reaction in [unknown(), problem()] {
        setup.fake.next(LOOK, reaction);
        let post = setup.publish("Fresh cake", None).await;
        setup.wait(&post, "published").await;
        assert_eq!(setup.fake.count(LIST), 2);
        setup.fake.take();
    }
}

#[tokio::test]
async fn a_thread_goes_on_if_piggy_cannot_ask_for_a_message() {
    for is_there in [true, false] {
        let setup = Setup::discord().await;
        let (go_on, ready) = oneshot::channel();
        for reaction in [works(), problem(), Reaction::Wait(ready)] {
            setup.fake.next(LOOK, reaction);
        }
        let post = setup.publish_thread(&["One", "Two", "Three"]).await;
        while setup.fake.count(LOOK) < 3 {
            tokio::task::yield_now().await;
        }
        if !is_there {
            setup.fake.service().discord.messages.pop();
        }
        go_on.send(Some(problem())).unwrap();
        let delivery = setup.wait(&post, "published").await;
        let (error, texts) = if is_there {
            (Value::Null, vec!["One", "Two", "Three"])
        } else {
            let error = "The thread stopped after 2 of its 3 posts, and the rest is missing. Discord refused this: Invalid Form Body. Unknown message.";
            (json!(error), vec!["One"])
        };
        assert_eq!(delivery["error"], error);
        assert_eq!(setup.message_texts(), texts);
        // Piggy did not have to look for one of them.
        assert_eq!(setup.fake.count(LIST), setup.fake.count(LOOK));
    }
}

#[tokio::test]
async fn without_the_history_piggy_does_not_say_that_nothing_is_there() {
    let setup = Setup::discord().await;
    let browser = setup.browser();
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(POST, Reaction::Wait(ready));
    let post = setup.publish("Fresh bread", None).await;
    setup.fake.until(POST).await;
    // Discord would answer with an empty list.
    setup.allow(VIEW | SEND);
    go_on.send(Some(Reaction::Lost)).unwrap();
    let missing = needs("Read Message History") + THEN_TEST;
    setup.could_not_look(&post, &missing).await;
    let channel = browser.channel_data(&setup.channel).await;
    assert_eq!(
        (&channel["state"], &channel["note"]),
        (&json!("reconnect"), &json!(missing))
    );

    // Either the user looks, or Piggy does as soon as it can.
    setup.allow(ALL);
    assert_eq!(
        browser.error_after_refresh(&setup.channel).await,
        Value::Null
    );
    browser.check().await;
    assert_eq!(setup.wait(&post, "published").await["error"], Value::Null);
    assert_eq!(setup.message_texts(), ["Fresh bread"]);
}

/// Somebody takes the right away when Piggy has read the newest messages, and the post is behind them.
#[tokio::test]
async fn a_right_that_goes_away_during_a_look_is_noticed() {
    let setup = Setup::discord().await;
    setup.fake.service().discord.add("900", "Fresh bread", 0);
    for _ in 0..100 {
        setup.fake.service().discord.add("77", "Thank you", 0);
    }
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(POST, problem());
    setup.fake.next(LIST, works());
    setup.fake.next(LIST, Reaction::Wait(ready));
    let post = setup.publish("Fresh bread", None).await;
    while setup.fake.count(LIST) < 2 {
        tokio::task::yield_now().await;
    }
    setup.allow(ALL & !HISTORY);
    go_on.send(None).unwrap();
    let missing = needs("Read Message History") + THEN_TEST;
    setup.could_not_look(&post, &missing).await;
}

#[tokio::test]
async fn a_post_can_be_behind_many_others() {
    // How many messages there are, how old the oldest one is, and whether that is enough to be sure.
    for (amount, minutes, state, pages) in [
        (250, -70, "failed", 4),
        (250, -90, "failed", 3),
        (1_001, 0, "unknown", 10),
    ] {
        let setup = Setup::discord().await;
        {
            let discord = &mut setup.fake.service().discord;
            for index in 0..amount {
                discord.add("77", "Thank you", if index == 0 { minutes } else { 0 });
            }
        }
        setup.fake.next(POST, problem());
        let post = setup.publish("Fresh bread", None).await;
        let delivery = setup.browser().outcome(&post, &setup.channel).await;
        let error = match state {
            "failed" => NOT_THERE,
            _ => {
                "Discord has so many posts that Piggy cannot tell whether this one is there. Look on Discord, and then say here what you found."
            }
        };
        assert_eq!(
            (&delivery["state"], &delivery["error"]),
            (&json!(state), &json!(error))
        );
        assert_eq!(setup.fake.count(LIST), pages);
    }
}

#[tokio::test]
async fn a_short_limit_does_not_end_a_look() {
    let setup = Setup::discord().await;
    for _ in 0..250 {
        setup.fake.service().discord.add("77", "Thank you", 0);
    }
    setup.fake.next(POST, problem());
    setup.fake.next(LIST, works());
    setup.fake.next(LIST, limit(0.3));
    let post = setup.publish("Fresh bread", None).await;
    let delivery = setup.browser().outcome(&post, &setup.channel).await;
    assert_eq!(delivery["error"], NOT_THERE);
    // Four pages, and one of them twice.
    assert_eq!(setup.fake.count(LIST), 5);
}

#[tokio::test]
async fn a_short_limit_does_not_make_a_post_unclear() {
    let setup = Setup::discord().await;
    for _ in 0..2 {
        setup.fake.next(LOOK, limit(0.3));
    }
    let post = setup.publish("Fresh bread", None).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    // Piggy did not have to look for it.
    let look = setup.look_at(0);
    assert_eq!(setup.fake.take(), [RIGHTS, POST, &look, &look, &look]);
}

#[tokio::test]
async fn piggy_does_not_mix_up_a_post_with_news_about_its_bot() {
    let setup = Setup::discord().await;
    {
        let discord = &mut setup.fake.service().discord;
        discord.add("900", "", 0);
        discord.messages[0].kind = 7;
    }
    setup.fake.next(POST, problem());
    let post = setup.publish("Fresh bread", None).await;
    assert_eq!(setup.error(&post, "failed").await, NOT_THERE);
}

/// The bot sent the same caption with another file at that time.
#[tokio::test]
async fn a_post_with_other_files_is_another_post() {
    let setup = Setup::discord().await;
    let [image, _, video] = setup.upload_files().await;
    {
        let discord = &mut setup.fake.service().discord;
        discord.add("900", "Look", 0);
        let file = (format!("{video}.mp4"), "video/mp4".to_owned(), MP4.len());
        discord.messages[0].files = vec![file];
    }
    setup.fake.next(POST, problem());
    let post = setup.publish_files("Look", &[&image], json!({})).await;
    let delivery = setup.browser().outcome(&post, &setup.channel).await;
    assert_eq!(delivery["state"], "unknown");
    assert_eq!(delivery["error"], SIMILAR);
}

#[tokio::test]
async fn a_look_for_an_old_attempt_skips_what_came_long_after() {
    let setup = Setup::discord().await;
    let browser = setup.browser();
    setup.fake.next(POST, problem());
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "failed").await;
    // That was last week. The clock of this computer was half an hour slow then.
    let week = 7 * 24 * 60;
    let sql = format!(
        "UPDATE delivery SET doubt = json_set(doubt, '$.submitted_at', unixepoch() - {}) RETURNING 1",
        week * 60
    );
    setup.server.sql(&sql).await;
    {
        let discord = &mut setup.fake.service().discord;
        for minute in 0..2_000 {
            discord.add("77", "Thank you", -minute);
        }
        discord.add("900", "Fresh bread", 30 - week);
        discord.add("77", "Hello", -90 - week);
    }
    setup.fake.take();
    browser.retry(&post, "Fresh bread", &setup.channel).await;
    let delivery = browser.outcome(&post, &setup.channel).await;
    assert_eq!(setup.fake.take(), [LIST, LIST]);
    assert_eq!(delivery["state"], "unknown");
    assert_eq!(delivery["error"], SIMILAR);
}

#[tokio::test]
async fn a_clock_that_is_ahead_does_not_hide_a_post() {
    let setup = Setup::discord().await;
    {
        // It arrived, but by the clock of this computer that was an hour ago.
        let discord = &mut setup.fake.service().discord;
        discord.add("900", "Fresh bread", -60);
        for _ in 0..100 {
            discord.add("77", "Thank you", -60);
        }
    }
    setup.fake.next(POST, problem());
    let post = setup.publish("Fresh bread", None).await;
    let delivery = setup.browser().outcome(&post, &setup.channel).await;
    assert_eq!(delivery["state"], "unknown");
    assert_eq!(delivery["error"], SIMILAR);
}

/// Discord does nothing before it has the whole request.
#[tokio::test]
async fn an_upload_that_is_cut_off_is_tried_again() {
    let setup = Setup::discord().await;
    let video = id();
    // More than the connection can hold until somebody reads it.
    let mut file = MP4.to_vec();
    file.resize(20_000_000, 0);
    let response = upload(&setup.browser(), &video, file).await;
    assert_eq!(response.status(), StatusCode::OK);
    setup.fake.next(POST, Reaction::Cut);
    let post = setup.publish_files("Look", &[&video], json!({})).await;
    let waits = |delivery: &Value| delivery["error"] != Value::Null;
    let browser = setup.browser();
    let delivery = browser.wait_until(&post, &setup.channel, waits).await;
    assert_eq!(delivery["state"], "pending");
    assert_eq!(delivery["error"], format!("{LOST} Piggy tries again."));
    setup.wait(&post, "published").await;
    assert_eq!(setup.fake.count(POST), 2);
    assert_eq!(setup.messages().len(), 1);
}

#[tokio::test]
async fn a_crash_while_a_post_is_sent_does_not_publish_it_twice() {
    for has_arrived in [true, false] {
        let setup = Setup::discord().await;
        let (go_on, ready) = oneshot::channel();
        let reaction = if has_arrived {
            Reaction::Silent
        } else {
            Reaction::Wait(ready)
        };
        setup.fake.next(POST, reaction);
        let post = setup.publish("Fresh bread", None).await;
        setup.fake.until(POST).await;
        while has_arrived && setup.messages().is_empty() {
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
        assert_eq!(setup.messages().len(), usize::from(has_arrived));
    }
}

#[tokio::test]
async fn a_backup_publishes_nothing_twice() {
    let setup = Setup::discord().await;
    let at = unix_now() + 1;
    let post = setup.publish("Fresh bread", Some(at)).await;
    // The user asked for it a week before, so that is not when Piggy sent it.
    let sql = "UPDATE delivery SET requested_at = requested_at - 7 * 86400 RETURNING 1";
    setup.server.sql(sql).await;
    let backup = setup.server.back_up().await;
    let delivery = setup.wait(&post, "published").await;
    assert!(delivery["published_at"].as_i64().unwrap() >= at);
    let setup = setup.crash().await;
    setup.fake.take();
    let setup = setup.restore(backup);
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["remote_id"], setup.messages()[0].id);
    assert_eq!(setup.fake.count(POST), 0);
    assert_eq!(setup.messages().len(), 1);
}

#[tokio::test]
async fn a_post_for_later_goes_out_when_it_is_due() {
    let setup = Setup::discord().await;
    let post = setup.publish("Fresh bread", later()).await;
    setup.wait(&post, "pending").await;
    let setup = setup.crash().await.start();
    assert_eq!(setup.wait(&post, "pending").await["error"], Value::Null);
    assert_eq!(setup.fake.take(), [""; 0]);
    setup.make_due().await;
    setup.wait(&post, "published").await;
    assert_eq!(setup.message_texts(), ["Fresh bread"]);
}

#[tokio::test]
async fn a_limit_only_delays_a_post() {
    let setup = Setup::discord().await;
    let browser = setup.browser();
    let is_delayed = |delivery: &Value| !delivery["check_at"].is_null();
    // Discord can say it before Piggy sends the post, too.
    for name in [POST, RIGHTS] {
        setup.fake.next(name, limit(39.2));
        let post = setup.publish("Fresh bread", None).await;
        let delivery = browser.wait_until(&post, &setup.channel, is_delayed).await;
        assert_eq!(delivery["state"], "pending");
        assert_eq!(
            delivery["error"],
            "Discord takes no more requests for now, because there were too many. Piggy tries again."
        );
        let wait = delivery["check_at"].as_i64().unwrap() - unix_now();
        assert!((35..=40).contains(&wait), "{wait}");
        setup.make_due().await;
        setup.wait(&post, "published").await;
    }
    assert_eq!(setup.messages().len(), 2);

    // Nobody sends the rest of a thread later, so it waits a bit.
    setup.fake.next(POST, works());
    setup.fake.next(POST, limit(0.3));
    let post = setup.publish_thread(&["One", "Two"]).await;
    let delivery = setup.wait(&post, "published").await;
    assert_eq!(delivery["error"], Value::Null);
    assert_eq!(setup.message_texts()[2..], ["One", "Two"]);
}

#[tokio::test]
async fn piggy_asks_for_all_rights_before_anything_goes_out() {
    let setup = Setup::discord().await;
    let browser = setup.browser();
    let [image, ..] = setup.upload_files().await;
    setup.allow(ALL & !ATTACH);
    let thread: [(&str, &[&str]); 2] = [("One", &[]), ("Two", &[&*image])];
    let post = setup.publish_all(&thread, json!({})).await;
    assert_eq!(setup.error(&post, "failed").await, NO_FILES);
    // The rest works.
    let post = setup.publish("Fresh bread", None).await;
    setup.wait(&post, "published").await;

    for (rights, problem) in [
        (ALL & !HISTORY, needs("Read Message History")),
        (ALL & !SEND, needs("Send Messages")),
        (0, NOT_VISIBLE.to_owned()),
    ] {
        let problem = format!("{problem}{THEN_TEST}");
        setup.allow(rights);
        let post = setup.publish_thread(&["Three", "Four"]).await;
        assert_eq!(setup.error(&post, "failed").await, problem);
        let data = browser.channel_data(&setup.channel).await;
        assert_eq!(
            (&data["state"], &data["note"]),
            (&json!("reconnect"), &json!(problem))
        );
        assert_eq!(browser.error_after_refresh(&setup.channel).await, problem);
        setup.allow(ALL);
        assert_eq!(
            browser.error_after_refresh(&setup.channel).await,
            Value::Null
        );
    }
    assert_eq!(setup.message_texts(), ["Fresh bread"]);

    // Somebody changes it in the last moment.
    let reason = "Missing Permissions";
    setup.fake.next(POST, refusal(403, 50013, reason));
    let post = setup.publish("Fresh cake", None).await;
    assert_eq!(
        setup.error(&post, "failed").await,
        format!(
            "Discord refused this: Missing Permissions. Allow the bot to write in the channel.{THEN_TEST}"
        )
    );
}

#[tokio::test]
async fn a_token_that_stops_working_can_be_replaced() {
    let setup = Setup::discord().await;
    let browser = setup.browser();
    for name in [RIGHTS, POST] {
        setup.fake.next(name, refusal(401, 0, "401: Unauthorized"));
        let post = setup.publish("Fresh cake", None).await;
        let problem =
            "Discord does not accept the bot token any more. Replace it in the settings of Piggy.";
        assert_eq!(setup.error(&post, "failed").await, problem);
        let data = browser.channel_data(&setup.channel).await;
        assert_eq!(
            (&data["state"], &data["note"]),
            (&json!("reconnect"), &json!(problem))
        );
        let channel = browser.connect_channel(&setup.fake, NEW_TOKEN, NEWS).await;
        assert_eq!(channel, setup.channel);
        browser.retry(&post, "Fresh cake", &setup.channel).await;
        setup.wait(&post, "published").await;
    }
    assert_eq!(setup.messages().len(), 2);
}

#[tokio::test]
async fn nothing_goes_out_for_an_account_that_was_removed() {
    let setup = Setup::discord().await;
    let (go_on, ready) = oneshot::channel();
    setup.fake.next(RIGHTS, Reaction::Wait(ready));
    let post = setup.publish("Fresh bread", None).await;
    setup.fake.until(RIGHTS).await;
    setup.wait(&post, "pending").await;
    setup.browser().remove_account(&setup.channel).await;
    go_on.send(None).unwrap();
    let gone = "This channel is not connected any more.";
    assert_eq!(setup.error(&post, "failed").await, gone);
    assert_eq!(setup.messages(), []);

    // While the next post of a thread waits.
    let setup = Setup::discord().await;
    setup.fake.next(POST, works());
    setup.fake.next(POST, limit(2.0));
    let post = setup.publish_thread(&["One", "Two"]).await;
    while setup.fake.count(POST) < 2 {
        tokio::task::yield_now().await;
    }
    setup.browser().remove_account(&setup.channel).await;
    assert_eq!(
        setup.error(&post, "published").await,
        format!("The thread stopped after 1 of its 2 posts, and the rest is missing. {gone}")
    );
    assert_eq!(setup.message_texts(), ["One"]);
}

#[tokio::test]
async fn the_last_look_at_the_account_comes_after_everything_else() {
    let setup = Setup::discord().await;
    let [image, ..] = setup.upload_files().await;
    let (login, mut submission) = setup.submission(&image).await;
    let client = setup.server.app.services.client(login);
    let gone = async { Err(Failure::refused("No")) };
    let failure = client.create(&submission, gone).await.err().unwrap();
    assert_eq!((&*failure.message, setup.fake.take()), ("No", vec![]));
    // The files are open by then, so it does not matter any more what happens to them.
    let file = submission.segments[0].media[0].local.path.clone();
    let delete = async {
        std::fs::remove_file(file).unwrap();
        Ok(())
    };
    assert!(client.create(&submission, delete).await.is_ok());
    assert_eq!(setup.messages().len(), 1);
    submission.until = unix_now();
    let late = client.create(&submission, async { Ok(()) }).await;
    let message = late.err().unwrap().message;
    assert_eq!(message, "It is too late for this now.");
}

#[tokio::test]
async fn a_bot_token_never_leaves_the_server_again() {
    let (log, _guard) = capture_log();
    tracing::info!("the log works");
    let setup = Setup::discord().await;
    let browser = setup.browser();
    let fake = &setup.fake;
    let mut answers = Vec::new();
    // A server that repeats the token in its answers. JSON can have every character in two forms.
    let talkative = |status: u16| {
        let reason = format!("The token {TOKEN} is wrong");
        let errors = json!({ "a": { "_errors": [{ "message": reason }] } });
        answer(
            status,
            json!({ "code": 50035, "message": reason, "errors": errors }),
        )
    };
    let escaped = |status: u16| {
        let token = TOKEN.replace('.', r"\u002e");
        Reaction::Raw(
            status,
            format!(r#"{{"code":50035,"message":"The token {token} is wrong"}}"#),
        )
    };
    let elsewhere: &'static [_] = Vec::leak(vec![(
        "location",
        &*String::leak(format!("https://example.com/{TOKEN}")),
    )]);
    for status in [200, 302, 400, 401, 403, 409, 429, 500] {
        for name in CHECK {
            fake.next(
                name,
                match status {
                    302 => Reaction::Answer(302, elsewhere, json!({})),
                    _ => talkative(status),
                },
            );
            answers.push(browser.add_channel(TOKEN, NEWS).await);
            fake.next(name, escaped(status));
            answers.push(browser.refresh_account(&setup.channel).await);
        }
        fake.next("GET /users/@me/guilds", talkative(status));
        answers.push(browser.find_channels(TOKEN).await);
    }
    for path in ["/api/accounts", "/api/accounts/discord/channels"] {
        let wrong = json!({ "network": "discord", "link": [], "token": [TOKEN] }).to_string();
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
        browser.connect_channel(fake, TOKEN, NEWS).await;
        fake.next(POST, reaction);
        let post = setup.publish("Look", None).await;
        browser.outcome(&post, &setup.channel).await;
    }
    for path in ["/api/accounts", "/api/sync/pull?since=0"] {
        answers.push(browser.send(Method::GET, path, Body::empty()).await);
    }
    // Nobody listens there.
    let server = Server::new();
    let nowhere = Browser::first(&server).await;
    let mut lost = nowhere.add_channel(TOKEN, NEWS).await;
    assert_eq!(
        json_body(&mut lost).await["error"],
        "Discord cannot be reached at the moment."
    );
    for mut answer in answers {
        let body = String::from_utf8(read_body(&mut answer).await.to_vec()).unwrap();
        assert!(!body.contains(KEY), "{body}");
        assert!(!format!("{:?}", answer.headers()).contains(KEY));
    }
    let log = String::from_utf8(lock(&log).clone()).unwrap();
    assert!(log.contains("the log works"));
    assert!(!log.contains(KEY), "{log}");
    assert!(TOKEN.contains(KEY) && NEW_TOKEN.contains(KEY));
}
