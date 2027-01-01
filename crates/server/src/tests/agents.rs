//! What agents can do through the MCP server, and what they cannot.

use std::{
    io,
    time::{Duration, Instant},
};

use futures_util::{FutureExt, StreamExt, stream};
use tokio::sync::oneshot;

use super::{
    ai::{SUBSCRIPTION, says},
    fake::{Fake, KEY, postiz_channel},
    media::{MP4, PNG, upload_png},
    people::add_person,
    publishing::{connect, later, publish},
    sync::{Browser, delete, forget_edits, id, save, segment, with_id},
    *,
};
use crate::{delivery, id::Id};

const VERSION: &str = "2026-07-28";
/// What a reverse proxy sends that does not pass on the host.
const HOST: &str = "piggy.internal:4747";

/// An AI agent with a token.
struct Agent<'a> {
    server: &'a Server,
    token: String,
}

impl Browser<'_> {
    async fn create_token(&self, name: &str) -> Response<Body> {
        let body = json!({ "name": name }).to_string();
        self.send(Method::POST, "/api/tokens", body).await
    }

    async fn tokens(&self) -> Value {
        let mut response = self.send(Method::GET, "/api/tokens", Body::empty()).await;
        json_body(&mut response).await
    }

    async fn revoke(&self, token: &Value) {
        let path = format!("/api/tokens/{}", token["id"].as_str().unwrap());
        let response = self.send(Method::DELETE, &path, Body::empty()).await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }

    async fn agent(&self, name: &str) -> Agent<'_> {
        let mut response = self.create_token(name).await;
        assert_eq!(response.status(), StatusCode::OK);
        let token = json_body(&mut response).await["secret"].take();
        Agent {
            server: self.server,
            token: token.as_str().unwrap().into(),
        }
    }

    async fn post_of(&self, draft: &Value) -> Value {
        let rows = self.rows("post").await.into_iter();
        let mut rows = rows.filter(|(id, _)| draft["id"] == **id);
        rows.next().unwrap().1
    }
}

fn rpc(method: &str, params: Value) -> axum::http::request::Builder {
    Request::post("/mcp")
        .header(header::HOST, HOST)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header("MCP-Protocol-Version", VERSION)
        .header("Mcp-Method", method)
        .header("Mcp-Name", params["name"].as_str().unwrap_or_default())
}

fn rpc_body(method: &str, mut params: Value) -> Body {
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": VERSION,
        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    Body::from(body.to_string())
}

impl Agent<'_> {
    async fn send(&self, method: &str, params: Value) -> Response<Body> {
        let request = rpc(method, params.clone())
            .header(header::AUTHORIZATION, format!("Bearer {}", self.token))
            .body(rpc_body(method, params))
            .unwrap();
        self.server.send(request).await
    }

    async fn call(&self, tool: &str, arguments: Value) -> Result<Value, String> {
        let params = json!({ "name": tool, "arguments": arguments });
        let mut response = self.send("tools/call", params).await;
        assert_eq!(response.status(), StatusCode::OK, "{tool}");
        let mut answer = json_body(&mut response).await;
        if let Some(message) = answer["error"]["message"].as_str() {
            return Err(message.into());
        }
        let text = answer["result"]["content"][0]["text"].take();
        let text = text.as_str().unwrap();
        match answer["result"]["isError"].as_bool() {
            Some(true) => Err(text.into()),
            _ => Ok(serde_json::from_str(text).unwrap()),
        }
    }

    async fn create(&self, text: &str) -> Value {
        let draft = json!({ "posts": [{ "text": text }] });
        self.call("create_draft", draft).await.unwrap()
    }

    /// Changes the first post of the version that the agent has.
    async fn edit(&self, draft: &Value, text: &str) -> Result<Value, String> {
        let post = json!({ "id": draft["posts"][0]["id"], "text": text });
        self.update(draft, json!({ "posts": [post] })).await
    }

    async fn update(&self, draft: &Value, mut change: Value) -> Result<Value, String> {
        change["draft"] = draft["id"].clone();
        change["version"] = draft["version"].clone();
        self.call("update_draft", change).await
    }

    /// The path that a file goes to.
    async fn offer(&self, arguments: Value) -> Result<String, String> {
        let offer = self.call("attach_file", arguments).await?;
        let path = offer["url"].as_str().unwrap().strip_prefix(ORIGIN).unwrap();
        assert!(offer["command"].as_str().unwrap().contains(path));
        Ok(path.into())
    }

    /// Like `curl -T`, without the token.
    async fn send_file(&self, path: &str, file: &'static [u8]) -> Response<Body> {
        let request = Request::put(path).body(Body::from(file)).unwrap();
        self.server.send(request).await
    }

    /// Sends a file, and does something else in the middle of it.
    async fn send_during(&self, path: &str, meanwhile: impl Future<Output = ()>) -> Response<Body> {
        let (has_started, start) = oneshot::channel();
        let (is_done, done) = oneshot::channel();
        let (first, rest) = PNG.split_at(20);
        let rest = stream::once(async move {
            has_started.send(()).unwrap();
            done.await.unwrap();
            io::Result::Ok(rest)
        });
        let body = Body::from_stream(stream::iter([Ok(first)]).chain(rest));
        let request = Request::put(path).body(body).unwrap();
        let meanwhile = async {
            start.await.unwrap();
            meanwhile.await;
            is_done.send(()).unwrap();
        };
        tokio::join!(self.server.send(request), meanwhile).0
    }

    async fn attach(&self, arguments: Value) -> Value {
        let path = self.offer(arguments).await.unwrap();
        let mut response = self.send_file(&path, PNG).await;
        assert_eq!(response.status(), StatusCode::OK);
        json_body(&mut response).await
    }
}

fn texts(posts: &Value) -> Vec<&str> {
    let posts = posts.as_array().unwrap().iter();
    posts.map(|post| post["text"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn a_draft_of_an_agent_reaches_the_browsers() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let mut events = browser.events().await.into_body().into_data_stream();
    events.next().await.unwrap().unwrap();
    assert!(events.next().now_or_never().is_none());

    let channels = agent.call("list_channels", json!({})).await.unwrap();
    let x = &channels["channels"][0];
    assert_eq!(
        (&x["platform"], &x["service"]),
        (&json!("X"), &json!("buffer"))
    );
    let rules = json!({ "channel": x["id"] });
    let rules = agent.call("get_channel_rules", rules).await.unwrap();
    assert_eq!(rules["rules"]["text_limit"], 280);

    let mastodon = browser.channel("mastodon").await;
    let linkedin = browser.channel("linkedin").await;
    let own = json!([{ "text": "Fresh bread" }]);
    let draft = json!({
        "posts": [{ "text": "Fresh bread" }, { "text": "Every\r\nmorning" }],
        "channels": [
            { "id": x["id"], "posts": [{ "text": "b".repeat(281) }] },
            { "id": mastodon },
            { "id": linkedin, "posts": own, "settings": { "firstComment": "Food" } },
        ],
    });
    let draft = agent.call("create_draft", draft).await.unwrap();
    // The browser hears about it at once.
    events.next().await.unwrap().unwrap();
    assert_eq!(draft["agent"], "Writer");
    let url = format!("{ORIGIN}/drafts/{}", draft["id"].as_str().unwrap());
    assert_eq!(draft["url"], url);
    let [first, second] = [&draft["channels"][0], &draft["channels"][1]];
    assert_eq!(first["characters"], json!([{ "used": 281, "limit": 280 }]));
    assert_eq!(first["problems"][0]["severity"], "error");
    assert_eq!(first["problems"][0]["post"], first["posts"][0]["id"]);
    assert_eq!(second["problems"], json!([]));
    assert_eq!(second["characters"][1]["used"], 13);

    let post = browser.post_of(&draft).await;
    assert_eq!(post["origin"], "Writer");
    assert_eq!(texts(&post["segments"]), ["Fresh bread", "Every\nmorning"]);
    assert_eq!(post["channels"], json!([x["id"], mastodon, linkedin]));
    let settings = &post["variants"][&linkedin]["settings"];
    assert_eq!(*settings, json!({ "firstComment": "Food" }));

    // The user's own drafts say that they are the user's.
    let own = browser.draft("Mine", &[]).await;
    let own = agent.call("read_draft", json!({ "draft": own })).await;
    assert_eq!(own.unwrap()["agent"], Value::Null);
    // Nothing went to the service.
    assert_eq!(fake.take(), [""; 0]);
}

#[tokio::test]
async fn the_tools_cannot_publish() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    let mut response = agent.send("tools/list", json!({})).await;
    let answer = json_body(&mut response).await;
    let tools = answer["result"]["tools"].as_array().unwrap();
    let mut names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    // Whoever adds one has to think about what agents may do.
    let expected = [
        "attach_file",
        "create_draft",
        "get_channel_rules",
        "list_channels",
        "list_drafts",
        "read_draft",
        "update_draft",
    ];
    assert_eq!(names, expected);

    // An agent that tries it anyway hears that nothing happened.
    let draft = json!({ "posts": [{ "text": "Hi" }], "publish_at": "2027-01-01T09:00:00Z" });
    let error = agent.call("create_draft", draft).await.unwrap_err();
    assert!(error.contains("publish_at"), "{error}");
    assert_eq!(server.sql("SELECT count(*) FROM post").await, 0);
}

#[tokio::test]
async fn a_post_that_may_be_out_stays_as_it_is() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let x = browser.channel("twitter").await;
    let post = browser.draft("Fresh bread", &[&x]).await;
    let draft = json!({ "draft": post });
    let with_image = json!({ "draft": post, "alt_text": "A loaf" });
    let before = agent.attach(with_image).await;
    let image = &before["posts"][0]["files"][0]["id"];
    let mut request = publish(&post, "Fresh bread", later(), &[&x]);
    request["deliveries"][0]["segments"][0]["media"] =
        json!([{ "id": image, "alt_text": "A loaf" }]);
    let image: Id = serde_json::from_value(image.clone()).unwrap();
    let is_locked = || {
        server
            .app
            .db
            .call(move |conn| delivery::is_locked(conn, image))
    };
    // Addresses from before it was published.
    let mut uploads = Vec::new();
    for _ in 0..6 {
        uploads.push(agent.offer(draft.clone()).await.unwrap());
    }
    assert_eq!(browser.push(request).await.0, Value::Null);
    assert!(is_locked().await.unwrap());
    let content = (browser.rows("post").await, browser.rows("media").await);

    let states = ["pending", "submitting", "scheduled", "published", "unknown"];
    let states = states.map(|state| format!("state = '{state}', doubt = NULL"));
    let doubt = json!({
        "content": { "segments": [], "settings": {} }, "reminder": false, "due_at": null, "submitted_at": 1,
    });
    // It failed, but an earlier attempt can still turn up.
    let doubtful = format!("state = 'failed', doubt = '{doubt}'");
    for state in states.into_iter().chain([doubtful]) {
        let set = format!("UPDATE delivery SET {state}");
        server
            .app
            .db
            .call(move |conn| conn.execute(&set, ()))
            .await
            .unwrap();

        let seen = agent.call("read_draft", draft.clone()).await.unwrap();
        assert_eq!(seen["version"], Value::Null, "{state}");
        assert!(seen["locked"].as_str().unwrap().contains("in Piggy"));
        let update = json!({ "remove_channels": [x], "posts": [{ "text": "Other" }] });
        let upload = uploads.pop().unwrap();
        let refusals = [
            agent.edit(&before, "Stale bread").await.unwrap_err(),
            agent.update(&before, update).await.unwrap_err(),
            agent.offer(draft.clone()).await.unwrap_err(),
            error(agent.send_file(&upload, PNG).await).await,
        ];
        for refusal in refusals {
            assert!(refusal.contains("cannot change it"), "{state}: {refusal}");
        }
        let list = agent.call("list_drafts", json!({})).await.unwrap();
        assert_eq!(list, json!({ "drafts": [] }), "{state}");
    }
    let after = (browser.rows("post").await, browser.rows("media").await);
    assert_eq!(after, content);

    // Once it certainly did not go out, it is a draft again. So agents never get to a post that is locked for the AI.
    for state in ["failed", "canceled"] {
        let set = format!("UPDATE delivery SET state = '{state}', doubt = NULL");
        server
            .app
            .db
            .call(move |conn| conn.execute(&set, ()))
            .await
            .unwrap();
        assert!(!is_locked().await.unwrap(), "{state}");
        let draft = agent.call("read_draft", draft.clone()).await.unwrap();
        agent.edit(&draft, state).await.unwrap();
    }
    // What the user confirmed is not what they would get now.
    browser
        .push(publish(&post, "Fresh bread", later(), &[&x]))
        .await;
    let delivery = browser.delivery(&post, &x).await.unwrap();
    assert_eq!(delivery["state"], "failed");
    assert_eq!(fake.take(), [""; 0]);
}

#[tokio::test]
async fn a_deleted_draft_does_not_come_back() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    let post = browser.draft("Hi", &[]).await;
    let draft = json!({ "draft": post });
    let before = agent.call("read_draft", draft.clone()).await.unwrap();
    let upload = agent.offer(draft.clone()).await.unwrap();
    browser.push(delete(&post, &[segment(&post, "Hi")])).await;

    let refusals = [
        agent.call("read_draft", draft.clone()).await.unwrap_err(),
        agent.edit(&before, "Hi there").await.unwrap_err(),
        agent.offer(draft).await.unwrap_err(),
        error(agent.send_file(&upload, PNG).await).await,
    ];
    assert_eq!(refusals, ["The user deleted this draft."; 4]);
    let list = agent.call("list_drafts", json!({})).await.unwrap();
    assert_eq!(list, json!({ "drafts": [] }));
    let unknown = json!({ "draft": id() });
    let error = agent.call("read_draft", unknown).await.unwrap_err();
    assert!(error.contains("no draft with this id"));
}

#[tokio::test]
async fn what_the_user_writes_at_the_same_time_stays() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let [x, linkedin] = [
        browser.channel("twitter").await,
        browser.channel("linkedin").await,
    ];
    let draft = agent.create("Fresh bread every morning").await;
    let (post, first) = (
        draft["id"].as_str().unwrap(),
        draft["posts"][0]["id"].as_str().unwrap(),
    );
    let from = |text| segment(first, text);

    // They change different words.
    browser
        .push(save(
            post,
            &[from("Fresh bread every morning")],
            &[from("Fresh rolls every morning")],
        ))
        .await;
    let merged = agent.edit(&draft, "Fresh bread every day").await.unwrap();
    assert_eq!(texts(&merged["posts"]), ["Fresh rolls every day"]);
    assert_eq!(merged["notes"], Value::Null);

    // They change the same words, and the agent does not know the latest version.
    browser
        .push(save(
            post,
            &[from("Fresh rolls every day")],
            &[from("Fresh cake every day")],
        ))
        .await;
    let refused = agent.edit(&merged, "Fresh buns every day").await.unwrap();
    assert_eq!(texts(&refused["posts"]), ["Fresh cake every day"]);
    assert!(
        refused["notes"][0]
            .as_str()
            .unwrap()
            .contains("in the meantime")
    );
    assert_eq!(texts(&refused["other_versions"]), ["Fresh buns every day"]);

    // The user takes out a channel and changes settings, and the agent changes the same things.
    let channels = json!([{ "id": x }, { "id": linkedin, "settings": { "firstComment": "Food" } }]);
    let both = agent
        .update(&refused, json!({ "channels": channels }))
        .await
        .unwrap();
    let out = json!({ "type": "save_channels", "post": post, "add": [], "remove": [x] });
    let spoiler = json!({
        "type": "save_settings", "post": post, "channel": linkedin, "settings": { "firstComment": "Cake" },
    });
    browser.push_all(&[with_id(out), with_id(spoiler)]).await;
    let link = json!({ "url": "https://acme.example" });
    let change = json!([
        { "id": x, "posts": [{ "text": "For X" }] },
        { "id": linkedin, "settings": { "firstComment": "Bread", "linkAttachment": link, "thread": null } },
    ]);
    let after = agent
        .update(&both, json!({ "channels": change }))
        .await
        .unwrap();
    assert_eq!(after["notes"].as_array().unwrap().len(), 2, "{after}");
    let channels = after["channels"].as_array().unwrap();
    assert_eq!(channels.len(), 1);
    let settings = json!({ "firstComment": "Cake", "linkAttachment": link });
    assert_eq!(channels[0]["settings"], settings);

    // What the agent repeats does not count, also if it could not choose it itself.
    let community = json!([{ "value": { "id": "1", "name": "Bread" } }]);
    let by_user = json!({
        "type": "save_settings", "post": post, "channel": linkedin, "settings": { "subreddit": community },
    });
    browser.push(with_id(by_user)).await;
    let read = json!({ "draft": post });
    let seen = agent.call("read_draft", read).await.unwrap();
    let same = seen["channels"][0]["settings"].clone();
    assert_eq!(same["subreddit"], community);
    let more = json!({
        "type": "save_settings", "post": post, "channel": linkedin, "settings": { "firstComment": "Pie" },
    });
    browser.push(with_id(more)).await;
    let change = json!({ "channels": [{ "id": linkedin, "settings": same }] });
    let after = agent.update(&seen, change).await.unwrap();
    assert_eq!(after["notes"], Value::Null);
    assert_eq!(after["channels"][0]["settings"]["firstComment"], "Pie");

    // A version of another draft is no base.
    let other = agent.create("Other").await;
    let wrong = json!({ "id": draft["id"], "version": other["version"], "posts": other["posts"] });
    let error = agent.edit(&wrong, "Hi").await.unwrap_err();
    assert!(error.contains("Read the draft again"), "{error}");
}

#[tokio::test]
async fn a_text_that_the_user_cleared_for_a_channel_stays_away() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let x = browser.channel("twitter").await;
    let draft = agent.create("Fresh bread").await;
    let own = json!([{ "id": x, "posts": [{ "text": "Offer: 12 dollars" }] }]);
    let draft = agent
        .update(&draft, json!({ "channels": own }))
        .await
        .unwrap();
    let own = draft["channels"][0]["posts"][0]["id"].as_str().unwrap();
    let clear = json!({
        "type": "save_variant", "post": draft["id"], "channel": x,
        "base": [segment(own, "Offer: 12 dollars")], "segments": [segment(own, "")],
    });
    assert_eq!(browser.push(with_id(clear)).await.0, Value::Null);

    // The agent did not read the draft again.
    let edit = json!([{ "id": x, "posts": [{ "id": own, "text": "Offer: 10 dollars" }] }]);
    let after = agent
        .update(&draft, json!({ "channels": edit }))
        .await
        .unwrap();
    assert_eq!(texts(&after["channels"][0]["posts"]), [""]);
    assert_eq!(texts(&after["other_versions"]), ["Offer: 10 dollars"]);
    let note = after["notes"][0].as_str().unwrap();
    assert!(note.contains("in the meantime"), "{note}");
}

#[tokio::test]
async fn an_agent_changes_what_it_wrote() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let linkedin = browser.channel("linkedin").await;
    let draft = agent.create("One").await;
    let first = &draft["posts"][0]["id"];

    // A thread in another order, and a text for one channel.
    let link = json!({ "url": "https://acme.example" });
    let change = json!({
        "posts": [{ "text": "Zero" }, { "id": first, "text": "One" }],
        "channels": [{ "id": linkedin, "posts": [{ "text": "Only for LinkedIn" }], "settings": { "firstComment": "Hi", "linkAttachment": link } }],
    });
    let draft = agent.update(&draft, change).await.unwrap();
    assert_eq!(texts(&draft["posts"]), ["Zero", "One"]);
    assert_eq!(texts(&draft["channels"][0]["posts"]), ["Only for LinkedIn"]);

    // What it does not name stays.
    let change = json!({ "channels": [{ "id": linkedin, "settings": { "firstComment": null } }] });
    let draft = agent.update(&draft, change).await.unwrap();
    assert_eq!(texts(&draft["posts"]), ["Zero", "One"]);
    assert_eq!(texts(&draft["channels"][0]["posts"]), ["Only for LinkedIn"]);
    assert_eq!(
        draft["channels"][0]["settings"],
        json!({ "linkAttachment": link })
    );

    // Back to the shared text, and one post less.
    let change = json!({
        "posts": [{ "id": first, "text": "One" }],
        "channels": [{ "id": linkedin, "posts": [] }],
    });
    let draft = agent.update(&draft, change).await.unwrap();
    assert_eq!(texts(&draft["posts"]), ["One"]);
    assert_eq!(draft["channels"][0]["posts"], Value::Null);
    let draft = agent
        .update(&draft, json!({ "remove_channels": [linkedin] }))
        .await
        .unwrap();
    assert_eq!(draft["channels"], json!([]));

    // The same content has the same version.
    let again = json!({ "draft": draft["id"] });
    let again = agent.call("read_draft", again).await.unwrap();
    assert_eq!(again, draft);

    // Nothing of a refused change stays.
    for (change, reason) in [
        (json!({ "posts": [] }), "at least one post"),
        (
            json!({ "posts": [{ "id": id(), "text": "" }] }),
            "no post with the id",
        ),
        (
            json!({ "posts": [{ "text": "", "files": [{ "id": id() }] }] }),
            "no file with the id",
        ),
        (
            json!({ "posts": [{ "text": "Hi" }], "channels": [{ "id": id() }] }),
            "no channel with the id",
        ),
        (
            json!({ "channels": [{ "id": linkedin }, { "id": linkedin }] }),
            "twice",
        ),
        (
            json!({ "channels": [{ "id": linkedin }], "remove_channels": [linkedin] }),
            "in `remove_channels`",
        ),
        (
            json!({ "posts": [{ "text": "Hi" }], "channels": [{ "id": linkedin, "settings": { "thread": [] } }] }),
            "a setting `thread`",
        ),
        (
            json!({ "posts": vec![json!({ "text": "Hi" }); 101] }),
            "at most 100 posts",
        ),
        (
            json!({ "posts": [{ "text": "a".repeat(100_001) }] }),
            "at most 100000 characters",
        ),
    ] {
        let error = agent.update(&draft, change).await.unwrap_err();
        assert!(error.contains(reason), "{error}");
    }
    let last = agent
        .call("read_draft", json!({ "draft": draft["id"] }))
        .await;
    assert_eq!(last.unwrap(), draft);
}

#[tokio::test]
async fn an_agent_attaches_images() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let x = browser.channel("twitter").await;
    let draft = json!({
        "posts": [{ "text": "One" }, { "text": "Two" }],
        "channels": [{ "id": x, "posts": [{ "text": "Only for X" }] }],
    });
    let draft = agent.call("create_draft", draft).await.unwrap();

    // Without a post, it goes to the start of every text.
    let with_alt_text = json!({ "draft": draft["id"], "alt_text": "A loaf" });
    let path = agent.offer(with_alt_text.clone()).await.unwrap();
    let wrong = agent.send_file(&path, b"<svg></svg>").await;
    assert_eq!(wrong.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let path = agent.offer(with_alt_text).await.unwrap();
    // The user goes on writing while the file is on its way.
    let (post, first) = (
        draft["id"].as_str().unwrap(),
        draft["posts"][0]["id"].as_str().unwrap(),
    );
    let second = segment(draft["posts"][1]["id"].as_str().unwrap(), "Two");
    let from = |text| [segment(first, text), second.clone()];
    browser.push(save(post, &from("One"), &from("First"))).await;
    let mut response = agent.send_file(&path, PNG).await;
    let draft = json_body(&mut response).await;
    assert_eq!(texts(&draft["posts"]), ["First", "Two"]);
    let file = &draft["posts"][0]["files"][0];
    assert_eq!(
        (&file["mime"], &file["alt_text"]),
        (&json!("image/png"), &json!("A loaf"))
    );
    assert_eq!(draft["posts"][1]["files"], json!([]));
    assert_eq!(draft["channels"][0]["posts"][0]["files"][0], *file);
    assert_eq!(server.sql("SELECT used FROM media").await, 1);

    // The address works once.
    let used = agent.send_file(&path, PNG).await;
    assert_eq!(used.status(), StatusCode::NOT_FOUND);

    // It can go to one post, and then change its alt text and its place.
    let second = json!([draft["posts"][1]["id"]]);
    let draft = agent
        .attach(json!({ "draft": draft["id"], "posts": second }))
        .await;
    let other = &draft["posts"][1]["files"][0];
    assert_eq!(other["alt_text"], "");
    let posts = json!([
        { "id": first, "text": "First", "files": [{ "id": other["id"], "alt_text": "Rolls" }, { "id": file["id"] }] },
        { "id": draft["posts"][1]["id"], "text": "Two", "files": [] },
    ]);
    let draft = agent
        .update(&draft, json!({ "posts": posts }))
        .await
        .unwrap();
    let files = draft["posts"][0]["files"].as_array().unwrap();
    let alt_texts: Vec<&Value> = files.iter().map(|file| &file["alt_text"]).collect();
    assert_eq!(alt_texts, ["Rolls", "A loaf"]);
    assert_eq!(draft["posts"][1]["files"], json!([]));

    // The user's text for the same image counts more.
    let mine = json!({
        "type": "save_alt_text", "media": file["id"], "post": post, "base": "A loaf", "text": "A dark loaf",
    });
    browser.push(with_id(mine)).await;
    let files = json!([{ "id": file["id"], "alt_text": "A white loaf" }]);
    let change = json!({ "posts": [{ "id": first, "text": "First", "files": files }] });
    let draft = agent.update(&draft, change).await.unwrap();
    assert_eq!(draft["posts"][0]["files"][0]["alt_text"], "A dark loaf");
    assert_eq!(texts(&draft["other_versions"]), ["A white loaf"]);

    let error = json!({ "draft": draft["id"], "posts": [id()] });
    let error = agent.offer(error).await.unwrap_err();
    assert!(error.contains("no post with the id"));
}

#[tokio::test]
async fn the_ai_describes_an_image_only_if_the_agent_does_not() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let agent = browser.agent("Writer").await;
    let id = agent.create("Hi").await["id"].clone();
    agent
        .attach(json!({ "draft": id, "alt_text": "A loaf" }))
        .await;
    agent.attach(json!({ "draft": id, "alt_text": " " })).await;

    let files = async || {
        let draft = agent.call("read_draft", json!({ "draft": id })).await;
        let files = draft.unwrap()["posts"][0]["files"].take();
        let files = files.as_array().unwrap().iter();
        files
            .map(|file| json!([file["alt_text"], file["alt_source"]]))
            .collect::<Vec<Value>>()
    };
    let by_agent = json!(["A loaf", "user"]);
    assert_eq!(files().await, [by_agent.clone(), json!(["", "pending"])]);
    server.write_alt_texts().await;
    assert_eq!(files().await, [by_agent, json!(["A cat.", "ai"])]);
}

#[tokio::test]
async fn an_address_for_a_file_ends_with_the_token() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    let draft = json!({ "draft": agent.create("Hi").await["id"] });
    let path = agent.offer(draft.clone()).await.unwrap();

    // Another site cannot use it either.
    let request = Request::put(&path)
        .header(header::ORIGIN, "https://evil.example")
        .body(Body::from(PNG))
        .unwrap();
    assert_eq!(server.send(request).await.status(), StatusCode::FORBIDDEN);

    browser.revoke(&browser.tokens().await[0]).await;
    let response = agent.send_file(&path, PNG).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(browser.rows("media").await, []);

    // There are never many of them.
    let agent = browser.agent("Other").await;
    let first = agent.offer(draft.clone()).await.unwrap();
    for _ in 0..100 {
        agent.offer(draft.clone()).await.unwrap();
    }
    assert_eq!(server.app.upload_tickets.lock().unwrap().len(), 100);
    let response = agent.send_file(&first, PNG).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_token_opens_nothing_but_the_mcp_server() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    assert!(agent.token.starts_with("piggy_"));
    for path in [
        "/api/tokens",
        "/api/sync/pull?since=0",
        "/api/connections",
        "/api/sync/events",
    ] {
        let bearer = format!("Bearer {}", agent.token);
        let request = Request::get(path)
            .header(header::AUTHORIZATION, bearer)
            // Not as a cookie either.
            .header(header::COOKIE, format!("piggy_session={}", agent.token))
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            server.send(request).await.status(),
            StatusCode::UNAUTHORIZED,
            "{path}"
        );
    }

    let session = browser.cookie.split_once('=').unwrap().1;
    for (name, value) in [
        (header::COOKIE, browser.cookie.clone()),
        (header::AUTHORIZATION, format!("Bearer {session}")),
        (header::AUTHORIZATION, format!("Basic {}", agent.token)),
        (header::AUTHORIZATION, "Bearer piggy_guess".into()),
        (header::AUTHORIZATION, "Bearer".into()),
    ] {
        let request = rpc("tools/list", json!({}))
            .header(name, value)
            .body(rpc_body("tools/list", json!({})))
            .unwrap();
        let response = server.send(request).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(header_value(&response, header::WWW_AUTHENTICATE), "Bearer");
    }

    browser.revoke(&browser.tokens().await[0]).await;
    let response = agent.send("tools/list", json!({})).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn other_sites_cannot_reach_the_mcp_server() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    for (origin, status) in [
        (ORIGIN, StatusCode::OK),
        ("https://evil.example", StatusCode::FORBIDDEN),
        ("null", StatusCode::FORBIDDEN),
    ] {
        let request = rpc("tools/list", json!({}))
            .header(header::ORIGIN, origin)
            .header(header::AUTHORIZATION, format!("bearer {}", agent.token))
            .body(rpc_body("tools/list", json!({})))
            .unwrap();
        assert_eq!(server.send(request).await.status(), status, "{origin}");
    }
}

#[tokio::test]
async fn agents_go_on_after_a_new_password() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    let response = browser.change_password(PASSWORD, PASSWORD).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let response = agent.send("tools/list", json!({})).await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn the_address_can_end_with_a_slash() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    for (token, status) in [
        (&*agent.token, StatusCode::OK),
        ("piggy_guess", StatusCode::UNAUTHORIZED),
    ] {
        let mut request = rpc("tools/list", json!({}))
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(rpc_body("tools/list", json!({})))
            .unwrap();
        *request.uri_mut() = "/mcp/".parse().unwrap();
        assert_eq!(server.send(request).await.status(), status);
    }
}

#[tokio::test]
async fn tokens_are_shown_once() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let mut response = browser.create_token("  Writer ").await;
    let created = json_body(&mut response).await;
    let secret = created["secret"].as_str().unwrap();
    let token = json!({
        "id": created["id"], "name": "Writer", "created_at": created["created_at"], "last_used_at": null,
    });
    assert_eq!(browser.tokens().await, json!([token]));
    let files =
        ["piggy.db", "piggy.db-wal"].map(|file| server.data_dir.path().join("data").join(file));
    for file in files {
        let content = std::fs::read(file).unwrap();
        assert!(
            !content
                .windows(secret.len())
                .any(|bytes| bytes == secret.as_bytes())
        );
    }

    for name in ["", "  ", "a\nb", &"a".repeat(51)] {
        let status = browser.create_token(name).await.status();
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{name:?}");
    }
    let status = browser.create_token("Writer").await.status();
    assert_eq!(status, StatusCode::CONFLICT);

    // The first use counts at once, and then only every few minutes.
    let agent = Agent {
        server: &server,
        token: secret.into(),
    };
    let changes = "SELECT total_changes()";
    let before = server.sql(changes).await;
    for _ in 0..3 {
        agent.send("tools/list", json!({})).await;
    }
    assert_eq!(server.sql(changes).await, before + 1);
    let last_used = "SELECT unixepoch() - last_used_at FROM token";
    assert!(server.sql(last_used).await < 5);
    server
        .sql("UPDATE token SET last_used_at = last_used_at - 300 RETURNING 1")
        .await;
    agent.send("tools/list", json!({})).await;
    assert!(server.sql(last_used).await < 5);
}

#[tokio::test]
async fn an_agent_that_runs_wild_is_slowed_down() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let [wild, calm] = [browser.agent("Wild").await, browser.agent("Calm").await];
    for _ in 0..120 {
        let status = wild.send("tools/list", json!({})).await.status();
        assert_eq!(status, StatusCode::OK);
    }
    let response = wild.send("tools/list", json!({})).await;
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let wait: u32 = header_value(&response, header::RETRY_AFTER)
        .parse()
        .unwrap();
    assert!((1..=60).contains(&wait));
    let status = calm.send("tools/list", json!({})).await.status();
    assert_eq!(status, StatusCode::OK);

    let too_long = json!({ "name": "create_draft", "arguments": { "posts": [{ "text": "a".repeat(1024 * 1024) }] } });
    let status = calm.send("tools/call", too_long).await.status();
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn the_list_has_the_last_changed_draft_first() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    let mut drafts = Vec::new();
    for text in ["One", "Two", "Three"] {
        drafts.push(agent.create(text).await);
    }
    agent.edit(&drafts[0], &"One ".repeat(100)).await.unwrap();
    let page = agent
        .call("list_drafts", json!({ "limit": 2 }))
        .await
        .unwrap();
    assert_eq!(texts(&page["drafts"]), ["One ".repeat(50), "Three".into()]);
    let next = json!({ "limit": 2, "before": page["next"] });
    let page = agent.call("list_drafts", next).await.unwrap();
    assert_eq!(texts(&page["drafts"]), ["Two"]);
    assert_eq!(page["next"], Value::Null);
}

#[tokio::test]
async fn older_clients_work_without_a_session() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    let request = |method: Method, body: Value| {
        Request::builder()
            .method(method)
            .uri("/mcp")
            .header(header::HOST, HOST)
            .header(header::AUTHORIZATION, format!("Bearer {}", agent.token))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let hello = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": { "name": "old", "version": "1" },
        },
    });
    let mut response = server.send(request(Method::POST, hello)).await;
    assert_eq!(response.headers().get("mcp-session-id"), None);
    let answer = json_body(&mut response).await;
    assert_eq!(answer["result"]["protocolVersion"], "2025-06-18");
    let instructions = answer["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("You cannot publish"));

    let ready = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let response = server.send(request(Method::POST, ready)).await;
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
    let mut response = server.send(request(Method::POST, list)).await;
    let answer = json_body(&mut response).await;
    assert_eq!(answer["result"]["tools"].as_array().unwrap().len(), 7);

    // There is no stream that somebody could leave open.
    let response = server.send(request(Method::GET, json!({}))).await;
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    // Clients look here for a way to sign in, and there is none.
    let response = server
        .get("/.well-known/oauth-protected-resource/mcp")
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        header_value(&response, header::CONTENT_TYPE),
        "application/json"
    );
}

#[tokio::test]
async fn a_browser_knows_the_origin_after_a_backup_was_restored() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let mut lost = save(&id(), &[], &[segment(&id(), "Hi")]);
    lost["origin"] = "Writer".into();
    let (_, row) = browser.push(lost.clone()).await;
    assert_eq!(row["data"]["origin"], "Writer");
    // Nobody can change it later.
    lost["id"] = id().into();
    lost["origin"] = "Other".into();
    let (_, row) = browser.push(lost).await;
    assert_eq!(row["data"]["origin"], "Writer");
}

#[tokio::test]
async fn an_image_of_the_user_does_not_disappear_unseen() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    let draft = agent.create("Hi").await;
    let (post, first) = (draft["id"].as_str().unwrap(), &draft["posts"][0]["id"]);
    let image = id();
    upload_png(&browser, &image).await;
    let with_image = json!({ "id": first, "text": "Hi", "media_ids": [image] });
    browser
        .push(save(
            post,
            &[segment(first.as_str().unwrap(), "Hi")],
            &[with_image],
        ))
        .await;

    let draft = agent.edit(&draft, "Hi there").await.unwrap();
    assert_eq!(draft["posts"][0]["files"][0]["id"], image);
    let draft = agent.edit(&draft, "Hello").await.unwrap();
    assert_eq!(draft["posts"][0]["files"][0]["id"], image);
}

#[tokio::test]
async fn a_draft_of_the_user_says_when_an_agent_worked_on_it() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let [first, second] = [browser.agent("First").await, browser.agent("Second").await];
    let x = browser.channel("twitter").await;
    let mut drafts = Vec::new();
    for _ in 0..3 {
        let draft = json!({ "draft": browser.draft("Hi", &[]).await });
        drafts.push(first.call("read_draft", draft).await.unwrap());
    }
    let agents = async || {
        let mut agents = Vec::new();
        for draft in &drafts {
            agents.push(browser.post_of(draft).await["origin"].take());
        }
        agents
    };
    // Reading is no change.
    assert_eq!(agents().await, [Value::Null, Value::Null, Value::Null]);

    let long_ago = forget_edits(&server).await;
    first.edit(&drafts[0], "Hi there").await.unwrap();
    let channels = json!({ "channels": [{ "id": x }] });
    second.update(&drafts[1], channels).await.unwrap();
    for (draft, is_edited) in drafts.iter().zip([true, true, false]) {
        let edited_at = browser.post_of(draft).await["edited_at"].take();
        assert_eq!(edited_at != long_ago, is_edited);
    }
    let draft = second.attach(json!({ "draft": drafts[2]["id"] })).await;
    assert_eq!(draft["agent"], "Second");
    first.edit(&draft, "Hello").await.unwrap();
    assert_eq!(agents().await, ["First", "Second", "Second"]);
}

#[tokio::test]
async fn what_the_user_removed_stays_away() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let [x, linkedin] = [
        browser.channel("twitter").await,
        browser.channel("linkedin").await,
    ];
    let own = |text| json!([{ "text": text }]);
    let draft = json!({
        "posts": [{ "text": "One" }, { "text": "Two" }],
        "channels": [{ "id": x, "posts": own("For X") }, { "id": linkedin, "posts": own("For LinkedIn") }],
    });
    let draft = agent.call("create_draft", draft).await.unwrap();
    let draft = agent
        .attach(json!({ "draft": draft["id"], "alt_text": "A loaf" }))
        .await;
    let post = draft["id"].as_str().unwrap();
    let raw = browser.post_of(&draft).await;
    let segments = raw["segments"].as_array().unwrap();
    let file = &draft["posts"][0]["files"][0]["id"];

    // The second post, the text for X, and all of LinkedIn.
    let shorter = save(post, segments, &segments[..1]);
    let own_text = &raw["variants"][&x]["segments"];
    let shared = json!({
        "type": "save_variant", "post": post, "channel": x, "base": own_text, "segments": null,
        "alt_texts": { file.as_str().unwrap(): "A loaf" },
    });
    let out = json!({ "type": "save_channels", "post": post, "add": [], "remove": [linkedin] });
    let answer = browser
        .push_all(&[shorter, with_id(shared), with_id(out)])
        .await;
    for result in answer["results"].as_array().unwrap() {
        assert_eq!(result["error"], Value::Null);
    }

    let of = |index: usize| &draft["channels"][index]["posts"][0]["id"];
    let change = json!({
        "posts": [
            { "id": draft["posts"][0]["id"], "text": "One more" },
            { "id": draft["posts"][1]["id"], "text": "Two more" },
        ],
        "channels": [
            { "id": x, "posts": [{ "id": of(0), "text": "More for X" }] },
            { "id": linkedin, "posts": [
                { "id": of(1), "text": "More for LinkedIn", "files": [{ "id": file, "alt_text": "Rolls" }] },
            ] },
        ],
    });
    let after = agent.update(&draft, change).await.unwrap();
    assert_eq!(texts(&after["posts"]), ["One more"]);
    assert_eq!(after["notes"].as_array().unwrap().len(), 3, "{after}");
    let channels = after["channels"].as_array().unwrap();
    assert_eq!((channels.len(), &channels[0]["posts"]), (1, &Value::Null));
    // It was in the part that did not count.
    assert_eq!(after["posts"][0]["files"][0]["alt_text"], "A loaf");

    // The user started from scratch.
    let segments = browser.post_of(&after).await["segments"].take();
    let new = [segment(&id(), "New")];
    let mut new = save(post, segments.as_array().unwrap(), &new);
    new["alt_texts"] = json!({ file.as_str().unwrap(): "A loaf" });
    browser.push(new).await;
    let last = agent.edit(&after, "Even more").await.unwrap();
    assert_eq!(texts(&last["posts"]), ["New"]);
}

#[tokio::test]
async fn an_agent_does_not_replace_what_it_cannot_see() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let linkedin = browser.channel("linkedin").await;
    let post = browser.draft("Hi", &[&linkedin]).await;
    let own = segment(&id(), "Written with care");
    let of_channel = |change: Value| {
        let mut change = with_id(change);
        change["post"] = json!(post);
        change["channel"] = json!(linkedin);
        change
    };
    let text = json!({ "type": "save_variant", "base": null, "segments": [own] });
    let comment = json!({ "type": "save_settings", "settings": { "firstComment": "Mine" } });
    let out = json!({ "type": "save_channels", "add": [], "remove": [linkedin] });
    browser
        .push_all(&[of_channel(text), of_channel(comment), of_channel(out)])
        .await;

    let mut late = of_channel(json!({ "type": "save_variant", "base": [own] }));
    late["segments"] = json!([segment(own["id"].as_str().unwrap(), "Written by hand")]);
    browser.push(late.clone()).await;
    late["id"] = json!(id());
    late["segments"] = json!([segment(own["id"].as_str().unwrap(), "Written at night")]);
    browser.push(late).await;
    let copies = browser.post_of(&json!({ "id": post })).await["copies"].take();
    assert_eq!(texts(&copies), ["Written at night"]);

    let draft = json!({ "draft": post });
    let draft = agent.call("read_draft", draft).await.unwrap();
    assert!(!draft.to_string().contains("Written"), "{draft}");
    let channel = json!({
        "id": linkedin, "posts": [{ "text": "Written fast" }], "settings": { "firstComment": "Other" },
    });
    let draft = agent
        .update(&draft, json!({ "channels": [channel] }))
        .await
        .unwrap();
    let channel = &draft["channels"][0];
    assert_eq!(texts(&channel["posts"]), ["Written by hand"]);
    assert_eq!(channel["settings"], json!({ "firstComment": "Mine" }));
    let versions = texts(&draft["other_versions"]);
    assert_eq!(versions, ["Written at night", "Written fast"]);
}

#[tokio::test]
async fn a_channel_that_the_user_works_on_stays() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let [x, linkedin, mastodon] = [
        browser.channel("twitter").await,
        browser.channel("linkedin").await,
        browser.channel("mastodon").await,
    ];
    let draft =
        json!({ "posts": [{ "text": "Hi" }], "channels": [{ "id": x }, { "id": linkedin }] });
    let draft = agent.call("create_draft", draft).await.unwrap();
    let post = &draft["id"];
    let comment = json!({
        "type": "save_settings", "post": post, "channel": linkedin, "settings": { "firstComment": "Mine" },
    });
    let add = json!({ "type": "save_channels", "post": post, "add": [mastodon], "remove": [] });
    browser.push_all(&[with_id(comment), with_id(add)]).await;

    let change = json!({ "remove_channels": [x, linkedin, mastodon] });
    let draft = agent.update(&draft, change).await.unwrap();
    let channels = draft["channels"].as_array().unwrap().iter();
    let channels: Vec<&Value> = channels.map(|channel| &channel["id"]).collect();
    assert_eq!(channels, [&linkedin, &mastodon]);
    assert_eq!(draft["notes"].as_array().unwrap().len(), 1, "{draft}");

    // Now the agent knows what is there. But the user decides who publishes it.
    let remind =
        json!({ "type": "save_settings", "post": post, "channel": mastodon, "reminder": true });
    browser.push(with_id(remind)).await;
    let change = json!({
        "remove_channels": [linkedin], "channels": [{ "id": mastodon, "reminder": false }],
    });
    let draft = agent.update(&draft, change).await.unwrap();
    assert_eq!(draft["channels"].as_array().unwrap().len(), 1);
    assert!(draft["notes"][0].as_str().unwrap().contains("`reminder`"));
    let variants = browser.post_of(&draft).await["variants"].take();
    assert_eq!(variants[&mastodon]["reminder"], true);

    // One that the user disconnected.
    let gone = "UPDATE channel SET data = json_set(data, '$.state', 'gone') RETURNING 1";
    server.sql(gone).await;
    let change = json!({ "channels": [{ "id": x }] });
    let error = agent.update(&draft, change).await.unwrap_err();
    assert!(error.contains("no channel with the id"), "{error}");
}

#[tokio::test]
async fn a_text_that_waits_for_the_user_stays() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    let draft = agent.create("On Thursday").await;
    let (post, first) = (
        draft["id"].as_str().unwrap(),
        draft["posts"][0]["id"].as_str().unwrap(),
    );
    let from = |text| segment(first, text);
    // Two devices of the user, of which one goes back to what the agent knows.
    for (base, text) in [
        ("On Thursday", "On Friday"),
        ("On Friday", "On Saturday"),
        ("On Friday", "On Thursday"),
    ] {
        browser.push(save(post, &[from(base)], &[from(text)])).await;
    }
    let after = agent.edit(&draft, "On Sunday").await.unwrap();
    assert_eq!(texts(&after["posts"]), ["On Saturday"]);
    let mut versions = texts(&after["other_versions"]);
    versions.sort_unstable();
    assert_eq!(versions, ["On Sunday", "On Thursday"]);
}

#[tokio::test]
async fn an_agent_describes_what_is_there() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let x = browser.channel("twitter").await;
    let draft = json!({
        "posts": [{ "text": "One" }, { "text": "Two" }],
        "channels": [{ "id": x, "posts": [{ "text": "For X" }] }],
    });
    let draft = agent.call("create_draft", draft).await.unwrap();
    let attach = json!({ "draft": draft["id"], "alt_text": "A pear" });
    let draft = agent.attach(attach).await;
    let file = &draft["posts"][0]["files"][0]["id"];
    let [one, two] = [0, 1].map(|index| draft["posts"][index]["id"].as_str().unwrap());
    let own = &draft["channels"][0]["posts"][0]["id"];
    let post = |id: &str, files: Value| json!({ "id": id, "text": "Hi", "files": files });
    let with = |text: &str| json!([{ "id": file, "alt_text": text }]);
    let change = |alt_text: &str, own_alt_text: &str| {
        json!({
            "posts": [post(one, with(alt_text)), post(two, json!([]))],
            "channels": [{ "id": x, "posts": [post(own.as_str().unwrap(), with(own_alt_text))] }],
        })
    };

    let error = agent.update(&draft, change("An apple", "A plum")).await;
    assert!(error.unwrap_err().contains("different alt texts"));
    // The old one is no wish.
    let draft = agent
        .update(&draft, change("An apple", "A pear"))
        .await
        .unwrap();
    assert_eq!(draft["posts"][0]["files"][0]["alt_text"], "An apple");

    // The user removes the first post, but the image is still in the text for X.
    let raw = browser.post_of(&draft).await;
    let segments = raw["segments"].as_array().unwrap();
    let alt_texts = json!({ file.as_str().unwrap(): "An apple" });
    let mut shorter = save(draft["id"].as_str().unwrap(), segments, &segments[1..]);
    shorter["alt_texts"] = alt_texts.clone();
    browser.push(shorter).await;
    // It does not come back in another post either.
    let stale = json!({ "posts": [post(one, with("An orange")), post(two, with("An orange"))] });
    let after = agent.update(&draft, stale).await.unwrap();
    assert_eq!(after["posts"][0]["files"], json!([]));
    assert!(after["notes"].to_string().contains("removed the file"));
    let own_file = &after["channels"][0]["posts"][0]["files"][0];
    assert_eq!(own_file["alt_text"], "An apple");

    // Nobody would see the text for a video.
    let video = json!({ "draft": draft["id"], "posts": [two], "alt_text": "A film" });
    let path = agent.offer(video).await.unwrap();
    let mut response = agent.send_file(&path, MP4).await;
    let draft = json_body(&mut response).await;
    let video = &draft["posts"][0]["files"][0];
    assert_eq!(
        (&video["mime"], &video["alt_text"]),
        (&json!("video/mp4"), &json!(""))
    );
    assert!(draft["notes"].to_string().contains("Only images"));
    let files = json!([{ "id": video["id"], "alt_text": "A film" }]);
    let change = json!({ "posts": [post(two, files)] });
    let draft = agent.update(&draft, change).await.unwrap();
    assert_eq!(draft["posts"][0]["files"][0]["alt_text"], "");
    assert!(draft["notes"].to_string().contains("Only images"));
}

#[tokio::test]
async fn a_file_can_arrive_too_late() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let x = browser.channel("twitter").await;
    let post = browser.draft("Hi", &[&x]).await;
    let draft = json!({ "draft": post });

    let path = agent.offer(draft.clone()).await.unwrap();
    let revoke = async { browser.revoke(&browser.tokens().await[0]).await };
    let response = agent.send_during(&path, revoke).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(error(response).await.contains("revoked"));

    let agent = browser.agent("Other").await;
    let path = agent.offer(draft.clone()).await.unwrap();
    let schedule = async {
        let answer = browser.push(publish(&post, "Hi", later(), &[&x])).await;
        assert_eq!(answer.0, Value::Null);
    };
    let response = agent.send_during(&path, schedule).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(error(response).await.contains("cannot change it"));
    let post = browser.post_of(&json!({ "id": post })).await;
    assert_eq!(post["segments"][0]["media_ids"], json!([]));
    assert_eq!(post["origin"], Value::Null);
    // Nothing is left that the AI could describe.
    assert_eq!(browser.rows("media").await, []);
    let files = server.data_dir.path().join("data/media");
    assert_eq!(std::fs::read_dir(files).unwrap().count(), 0);

    // Nobody can use an address that was forgotten somewhere.
    let draft = agent.create("Hi").await;
    let path = agent.offer(json!({ "draft": draft["id"] })).await.unwrap();
    for (_, start) in server.app.upload_tickets.lock().unwrap().values_mut() {
        *start = Instant::now()
            .checked_sub(Duration::from_secs(15 * 60))
            .unwrap();
    }
    let response = agent.send_file(&path, PNG).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn what_agents_saw_is_not_kept_forever() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    let draft = agent.create("Hi").await;
    let count = "SELECT count(*) FROM seen_draft";
    assert_eq!(server.sql(count).await, 1);

    let week = 7 * 24 * 60 * 60;
    let age = format!("UPDATE seen_draft SET seen_at = seen_at - {week} - 1 RETURNING 1");
    server.sql(&age).await;
    let error = agent.edit(&draft, "Hello").await.unwrap_err();
    assert!(error.contains("Read the draft again"), "{error}");
    let read = json!({ "draft": draft["id"] });
    let draft = agent.call("read_draft", read).await.unwrap();
    server.sql(&age).await;
    let other = agent.create("Other").await;
    assert_eq!(server.sql(count).await, 1);

    let many = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 300)
        INSERT INTO seen_draft SELECT 'old ' || i, '{}', unixepoch() - 60 FROM n RETURNING 1";
    server.sql(many).await;
    let read = json!({ "draft": draft["id"] });
    agent.call("read_draft", read).await.unwrap();
    assert_eq!(server.sql(count).await, 200);
    // The latest ones are still there.
    agent.edit(&other, "Another").await.unwrap();
    agent.edit(&draft, "Hello").await.unwrap();
}

#[tokio::test]
async fn an_agent_that_tries_again_changes_nothing_twice() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    let draft = agent.create("One").await;
    let same = agent.edit(&draft, "One").await.unwrap();
    assert_eq!(same["version"], draft["version"]);

    let more =
        json!({ "posts": [{ "id": draft["posts"][0]["id"], "text": "One" }, { "text": "Two" }] });
    let after = agent.update(&draft, more.clone()).await.unwrap();
    let error = agent.update(&draft, more).await.unwrap_err();
    assert!(error.contains("changed it already"), "{error}");
    let read = json!({ "draft": draft["id"] });
    assert_eq!(agent.call("read_draft", read.clone()).await.unwrap(), after);

    // The user goes back to the same text, and an agent reads it.
    let post = draft["id"].as_str().unwrap();
    let segments = browser.post_of(&draft).await["segments"].take();
    let segments = segments.as_array().unwrap();
    browser.push(save(post, segments, &segments[..1])).await;
    let again = agent.call("read_draft", read).await.unwrap();
    assert_eq!(again["posts"], draft["posts"]);
    let error = agent.edit(&draft, "One more").await.unwrap_err();
    assert!(error.contains("changed it already"), "{error}");
}

#[tokio::test]
async fn an_image_can_be_in_several_places() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let [x, linkedin] = [
        browser.channel("twitter").await,
        browser.channel("linkedin").await,
    ];
    let draft = json!({
        "posts": [{ "text": "Hi" }], "channels": [{ "id": x, "posts": [{ "text": "For X" }] }],
    });
    let draft = agent.call("create_draft", draft).await.unwrap();
    let draft = agent
        .attach(json!({ "draft": draft["id"], "alt_text": "A loaf" }))
        .await;
    let post = draft["id"].as_str().unwrap();
    let file = &draft["posts"][0]["files"][0]["id"];
    let with = |text: &str| json!([{ "id": file, "alt_text": text }]);
    let describe = |text: &str| {
        with_id(json!({
            "type": "save_alt_text", "media": file, "post": post, "base": "A loaf", "text": text,
        }))
    };

    // The agent describes it, and the user takes that back.
    let files = json!([{ "id": draft["posts"][0]["id"], "text": "Hi", "files": with("A roll") }]);
    let after = agent
        .update(&draft, json!({ "posts": files }))
        .await
        .unwrap();
    let mut back = describe("A loaf");
    back["base"] = json!("A roll");
    browser.push(back).await;
    let read = json!({ "draft": post });
    let again = agent.call("read_draft", read).await.unwrap();
    assert_eq!(again["posts"], draft["posts"]);
    let error = agent
        .update(&draft, json!({ "posts": files }))
        .await
        .unwrap_err();
    assert!(error.contains("changed it already"), "{error}");
    assert_ne!(after["version"], again["version"]);
    let draft = again;

    browser.push(describe("A dark loaf")).await;

    // The user takes out the channel, and the image out of the shared text. Only the text for the channel
    // still has it, and nobody sees that one.
    let raw = browser.post_of(&draft).await;
    let without = [segment(raw["segments"][0]["id"].as_str().unwrap(), "Hi")];
    let mut save = save(post, raw["segments"].as_array().unwrap(), &without);
    save["alt_texts"] = json!({ file.as_str().unwrap(): "A dark loaf" });
    let out = json!({ "type": "save_channels", "post": post, "add": [], "remove": [x] });
    browser.push_all(&[save, with_id(out)]).await;
    let own = json!([{ "text": "For LinkedIn", "files": with("A roll") }]);
    let change = json!({ "channels": [{ "id": linkedin, "posts": own }] });
    let draft = agent.update(&draft, change).await.unwrap();
    assert_eq!(draft["channels"][0]["posts"][0]["files"], json!([]));
    assert!(draft["notes"].to_string().contains("removed the file"));
    let alt_text = async || {
        let rows = browser.rows("media").await;
        rows[0].1["alt_text"].clone()
    };
    assert_eq!(alt_text().await, "A dark loaf");

    // Another post with the same image is on its way.
    let other = browser.draft("Other", &[&linkedin]).await;
    let with_image = |text: &str| json!({ "id": other, "text": text, "media_ids": [file] });
    let (before, after) = (segment(&other, "Other"), with_image("Other"));
    let mut change = super::sync::save(&other, &[before], &[after]);
    change["alt_texts"] = json!({ file.as_str().unwrap(): "A dark loaf" });
    let mut publish = publish(&other, "Other", later(), &[&linkedin]);
    publish["deliveries"][0]["segments"][0]["media"] =
        json!([{ "id": file, "alt_text": "A dark loaf" }]);
    let answer = browser.push_all(&[change, publish]).await;
    assert_eq!(answer["results"][1]["error"], Value::Null);

    let third = browser.draft("Third", &[]).await;
    let mut image = json!({ "id": third, "text": "Third", "media_ids": [file] });
    let mut change = super::sync::save(&third, &[segment(&third, "Third")], &[image.take()]);
    change["alt_texts"] = json!({ file.as_str().unwrap(): "A dark loaf" });
    browser.push(change).await;
    let third = agent
        .call("read_draft", json!({ "draft": third }))
        .await
        .unwrap();
    let post = json!({ "id": third["id"], "text": "Third", "files": with("A roll") });
    let after = agent
        .update(&third, json!({ "posts": [post] }))
        .await
        .unwrap();
    assert!(after["notes"].to_string().contains("so its alt text stays"));
    assert_eq!(alt_text().await, "A dark loaf");
}

#[tokio::test]
async fn there_are_limits_for_everything_that_grows() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;

    // Texts that wait for the user.
    let draft = json!({ "posts": vec![json!({ "text": "Fresh bread" }); 20] });
    let draft = agent.call("create_draft", draft).await.unwrap();
    let post = &draft["id"];
    let all = |text: &str| {
        let posts = draft["posts"].as_array().unwrap().iter();
        let all = posts.map(|post| segment(post["id"].as_str().unwrap(), text));
        all.collect::<Vec<_>>()
    };
    let id = post.as_str().unwrap();
    let change = save(id, &all("Fresh bread"), &all("Fresh cake"));
    browser.push(change).await;
    let mut posts = json!(all("Fresh buns"));
    for post in posts.as_array_mut().unwrap() {
        post.as_object_mut().unwrap().remove("media_ids");
    }
    let change = json!({ "posts": posts });
    let draft = agent.update(&draft, change).await.unwrap();
    assert_eq!(texts(&draft["other_versions"]), ["Fresh buns"; 20]);
    // They are in no version, because agents cannot change them.
    let copies =
        "SELECT count(*) FROM seen_draft WHERE json_array_length(data, '$.post.copies') > 0";
    assert_eq!(server.sql(copies).await, 0);
    let refusals = [
        agent.edit(&draft, "Fresh rolls").await.unwrap_err(),
        agent.offer(json!({ "draft": post })).await.unwrap_err(),
    ];
    for refusal in refusals {
        assert!(refusal.contains("choose between them"), "{refusal}");
    }

    // Files, which are easier to count in another post.
    let draft = json!({ "posts": [{ "text": "One" }, { "text": "Two" }] });
    let mut draft = agent.call("create_draft", draft).await.unwrap();
    let posts = [0, 1].map(|index| draft["posts"][index]["id"].clone());
    for index in 0..51 {
        let post = &posts[usize::from(index == 50)];
        let file = json!({ "draft": draft["id"], "posts": [post] });
        draft = agent.attach(file).await;
    }
    let file = json!({ "draft": draft["id"], "posts": [posts[0]] });
    let error = agent.offer(file).await.unwrap_err();
    assert!(error.contains("at most 50 files"), "{error}");
    let files = [0, 1].map(|index| draft["posts"][index]["files"].as_array().unwrap().clone());
    let all = json!([{ "text": "All", "files": files.concat().iter()
        .map(|file| json!({ "id": file["id"] })).collect::<Vec<_>>() }]);
    let error = agent.update(&draft, json!({ "posts": all })).await;
    assert!(error.unwrap_err().contains("at most 50 files"));

    let long = json!({ "draft": draft["id"], "alt_text": "a".repeat(10_001) });
    let error = agent.offer(long).await.unwrap_err();
    assert!(error.contains("at most 10000 characters"), "{error}");

    for index in 1..50 {
        let status = browser.create_token(&format!("{index}")).await.status();
        assert_eq!(status, StatusCode::OK);
    }
    let status = browser.create_token("One more").await.status();
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn an_agent_hears_that_a_channel_is_paused() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let x = browser.channel("twitter").await;
    let pause = "UPDATE channel SET data = json_set(data, '$.note', 'Paused.')";
    server.sql(&format!("{pause} RETURNING 1")).await;
    let draft = json!({ "posts": [{ "text": "Hi" }], "channels": [{ "id": x }] });
    let draft = agent.call("create_draft", draft).await.unwrap();
    let problem = json!({ "severity": "warning", "message": "Paused." });
    assert_eq!(draft["channels"][0]["problems"], json!([problem]));
    let channels = agent.call("list_channels", json!({})).await.unwrap();
    assert_eq!(channels["channels"][0]["problem"], "Paused.");
}

#[tokio::test]
async fn an_agent_writes_for_a_manual_channel_but_publishes_nothing() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let x = browser.add_manual("x", "Bakery").await;
    let agent = browser.agent("Writer").await;
    let channels = agent.call("list_channels", json!({})).await.unwrap();
    let channel = &channels["channels"][0];
    assert_eq!(
        (&channel["service"], &channel["platform"]),
        (&json!("direct"), &json!("X"))
    );
    assert_eq!(channel["problem"], Value::Null);
    let draft = json!({ "posts": [{ "text": "a".repeat(281) }], "channels": [{ "id": x }] });
    let draft = agent.call("create_draft", draft).await.unwrap();
    assert_eq!(draft["channels"][0]["problems"][0]["severity"], "error");
    let draft = agent.edit(&draft, "Fresh bread").await.unwrap();
    assert_eq!(draft["channels"][0]["problems"], json!([]));
    assert_eq!(browser.rows("delivery").await, []);
}

#[tokio::test]
async fn an_agent_hears_which_channels_are_the_same_account() {
    let fake = Fake::start().await;
    fake.service().channels[2]["name"] = "@Bakery".into();
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let agent = browser.agent("Writer").await;
    let list = async || agent.call("list_channels", json!({})).await.unwrap();
    assert_eq!(list().await["same_accounts"], Value::Null);

    let mut channels = [
        postiz_channel("p1", "x"),
        postiz_channel("p2", "linkedin-page"),
        // Another account, and another one on Mastodon.
        postiz_channel("p3", "bluesky"),
        postiz_channel("p4", "mastodon"),
    ];
    channels[0]["profile"] = "@Twitter".into();
    channels[1]["profile"] = "linkedin".into();
    fake.service().channels = channels.into();
    let postiz = json!({ "url": fake.url.as_str(), "api_key": KEY });
    browser.connect("postiz", postiz).await;
    // Buffer does not say on which server its account is.
    browser.connect_mastodon(&fake, KEY).await;

    let list = list().await;
    let id = |service: &str, platform: &str| {
        let mut channels = list["channels"].as_array().unwrap().iter();
        let is_it = |one: &&Value| one["service"] == service && one["platform"] == platform;
        channels.find(is_it).unwrap()["id"].clone()
    };
    assert_eq!(
        list["same_accounts"],
        json!([
            [id("buffer", "X"), id("postiz", "X")],
            [id("buffer", "LinkedIn"), id("postiz", "LinkedIn Page")],
            [id("buffer", "Mastodon"), id("direct", "Mastodon")],
        ])
    );
}

#[tokio::test]
async fn an_agent_writes_for_an_account_that_piggy_publishes_to_by_itself() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    let agent = browser.agent("Writer").await;
    let none = agent.call("list_channels", json!({})).await.unwrap();
    assert!(none["note"].as_str().unwrap().contains("connects accounts"));

    let id = browser.connect_mastodon(&fake, KEY).await;
    let channels = agent.call("list_channels", json!({})).await.unwrap();
    assert_eq!(
        channels["channels"],
        json!([{
            "id": id, "name": "The Bakery", "platform": "Mastodon", "service": "direct",
            "handle": "bakery@example.social",
        }])
    );
    let rules = json!({ "channel": id });
    let rules = agent.call("get_channel_rules", rules).await.unwrap();
    assert_eq!(rules["reported_text_limit"], 500);
    assert_eq!(rules["rules"]["counted_setting"], "spoiler_text");

    let settings = json!({ "visibility": "followers_only", "spoiler_text": "Food" });
    let channel = json!({ "id": id, "settings": settings });
    let draft = json!({ "posts": [{ "text": "Fresh bread" }], "channels": [channel] });
    let draft = agent.call("create_draft", draft).await.unwrap();
    let channel = &draft["channels"][0];
    assert_eq!(channel["problems"], json!([]));
    assert_eq!(channel["characters"], json!([{ "used": 15, "limit": 500 }]));
    let change = json!({ "channels": [{ "id": id, "settings": { "visibility": "direct" } }] });
    let draft = agent.update(&draft, change).await.unwrap();
    let problem = &draft["channels"][0]["problems"][0];
    assert_eq!(
        (&problem["setting"], &problem["severity"]),
        (&json!("visibility"), &json!("error"))
    );
    // No access token, and nothing went out.
    assert!(!channels.to_string().contains(KEY) && !rules.to_string().contains(KEY));
    assert_eq!(fake.take(), [""; 0]);
}

#[tokio::test]
async fn an_agent_hears_whether_somebody_is_in_the_address_book() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = Browser::first(&server).await;
    let channel = browser.connect_mastodon(&fake, KEY).await;
    let handle = json!({ "mastodon": "@alice@example.social" });
    let alice = json!({ "name": "Alice", "texts": handle });
    browser.push(add_person(&id(), alice)).await;

    let agent = browser.agent("Writer").await;
    let draft = json!({
        "posts": [{ "text": "Hi @{Alice}" }, { "text": "Hi @{Bob}" }],
        "channels": [{ "id": channel }],
    });
    let draft = agent.call("create_draft", draft).await.unwrap();
    // The agent goes on with what it wrote, and hears how long it is there.
    assert_eq!(texts(&draft["posts"]), ["Hi @{Alice}", "Hi @{Bob}"]);
    let channel = &draft["channels"][0];
    // Mastodon does not count the server.
    assert_eq!(channel["characters"][0]["used"], 9);
    let problems = channel["problems"].as_array().unwrap();
    let [problem] = &problems[..] else {
        panic!("{problems:?}");
    };
    assert_eq!(problem["severity"], "warning");
    let message = problem["message"].as_str().unwrap();
    assert!(message.contains("is called “Bob”"), "{message}");
}
