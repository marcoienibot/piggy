//! The programs here are shell scripts that play the part of `claude` and `codex`.

use std::{collections::BTreeSet, fs, os::unix::fs::symlink, path::Path};

use axum::body::BodyDataStream;
use futures_util::StreamExt;
use rusqlite::Connection;
use rustix::process::{Pid, test_kill_process};

use super::{
    fake::Fake,
    media::upload_png,
    publishing::{connect, later, publish},
    sync::{Browser, delete, id, save, segment, with_id},
    *,
};
use crate::ai::alt_text;

pub const SUBSCRIPTION: &str = r#"{"apiProvider":"firstParty","subscriptionType":"Plan"}"#;
const READY: &str = r#"{"type":"system","subtype":"init","tools":["StructuredOutput"],"mcp_servers":[],"apiKeySource":"none"}"#;

/// The models that the fake `claude` offers. Only the first two are for Piggy.
const MODELS: &str = r#"[
{"value":"opus","resolvedModel":"claude-opus-9","displayName":"Opus"},
{"value":"sonnet","resolvedModel":"claude-sonnet-9","displayName":"Sonnet"},
{"value":"default","resolvedModel":"claude-opus-9","displayName":"Default"},
{"value":"fable","resolvedModel":"claude-fable-9","displayName":"Fable"},
{"value":"opus[1m]","resolvedModel":"claude-opus-9[1m]","displayName":"Opus (1M context)"},
{"value":"old","resolvedModel":"claude-opus-8","displayName":"Old","overflow":true}
]"#;

/// Prints an answer of `claude`.
pub fn says(text: &str) -> String {
    let result = json!({ "type": "result", "structured_output": { "text": text } });
    format!("cat <<'END'\n{READY}\n{result}\nEND\n")
}

/// A `codex` that is signed in as `login` says, and runs `exec` when it is asked something.
fn codex(login: &str, exec: &str) -> String {
    let models = json!({ "models": [
        { "slug": "hidden", "display_name": "Hidden", "visibility": "hide" },
        { "slug": "luna", "display_name": "Luna", "visibility": "list", "shell_type": "shell",
            "tool_mode": "code", "context_window": 1000 },
    ] });
    format!(
        "case \"$1 $2\" in
        'login status') echo '{login}' >&2 ;;
        'debug models') echo '{models}' ;;
        'features list') echo 'shell_tool  stable        true
old_tool    removed       false
new_tool    experimental  false' ;;
        *) {exec}
        ;;
        esac"
    )
}

/// Prints an answer of `codex`.
fn codex_says(text: &str) -> String {
    let text = json!({ "text": text }).to_string();
    let item =
        json!({ "type": "item.completed", "item": { "type": "agent_message", "text": text }});
    format!("cat >\"$0.input\"; cat <<'END'\n{item}\n{{\"type\":\"turn.completed\"}}\nEND\n")
}

impl Server {
    fn program(&self, name: &str) -> PathBuf {
        self.data_dir.path().join(name)
    }

    /// What a fake program left behind.
    fn left(&self, name: &str) -> String {
        fs::read_to_string(self.program(name)).unwrap_or_default()
    }

    fn install(&self, name: &str, script: &str) {
        fs::write(self.program(&format!("{name}.sh")), script).unwrap();
        let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/program.sh");
        let _ = symlink(program, self.program(name));
    }

    /// Installs a `claude` that shakes hands, and then runs `answer` with the prompt in `$prompt`.
    pub fn install_claude(&self, account: &str, answer: &str) {
        let hello = format!(
            r#"{{"type":"control_response","response":{{"response":{{"account":{account},"models":{MODELS}}}}}}}"#
        );
        let hello = hello.replace('\n', "");
        let script = format!(
            "printf '%s\\n' \"$@\" >\"$0.args\"; env >\"$0.env\"; pwd >\"$0.dir\"; ls -A >\"$0.files\"
            read -r hello; echo '{hello}'
            read -r prompt || exit 0
            printf '%s' \"$prompt\" >\"$0.prompt\"; echo run >>\"$0.runs\"
            {answer}"
        );
        self.install("claude", &script);
    }

    /// Writes the pending alt texts without waiting until they are due.
    pub async fn write_alt_texts(&self) {
        let now = "UPDATE media SET alt_due = min(alt_due, 1)";
        self.app.write(|conn| conn.execute(now, ())).await.unwrap();
        assert_eq!(alt_text::write_pending(&self.app).await.unwrap(), None);
    }

    /// How often `claude` was asked something.
    fn runs(&self) -> usize {
        self.left("claude.runs").lines().count()
    }
}

/// The progress of a run. Dropping it is what a browser does to cancel.
struct Events(BodyDataStream);

impl Events {
    async fn next(&mut self) -> Option<Value> {
        let chunk = self.0.next().await?.unwrap();
        let event = str::from_utf8(&chunk).unwrap().strip_prefix("data: ");
        Some(serde_json::from_str(event.unwrap()).unwrap())
    }

    async fn state(&mut self) -> String {
        let event = self.next().await.unwrap();
        event["state"].as_str().unwrap().to_owned()
    }

    async fn last(mut self) -> Value {
        let mut last = Value::Null;
        while let Some(event) = self.next().await {
            last = event;
        }
        last
    }
}

impl Browser<'_> {
    async fn ai(&self) -> Value {
        let mut response = self.send(Method::GET, "/api/ai", Body::empty()).await;
        json_body(&mut response).await
    }

    async fn ask(&self, request: Value) -> Events {
        let body = request.to_string();
        let response = self.send(Method::POST, "/api/ai/edit", body).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["x-accel-buffering"], "no");
        Events(response.into_body().into_data_stream())
    }

    /// The last event of a run.
    async fn edit(&self, post: &str, model: &str) -> Value {
        let request = json!({ "instruction": "Fix it", "post": post, "model": model });
        self.ask(request).await.last().await
    }

    async fn write_alt_text(&self, media: &str) -> Response<Body> {
        let body = json!({ "media": media }).to_string();
        self.send(Method::POST, "/api/ai/alt-text", body).await
    }

    /// The data of a row, or null.
    async fn data(&self, id: &str) -> Value {
        let (rows, _) = self.pull(0, false).await;
        let row = rows.into_iter().find(|row| row["id"] == id);
        row.map_or(Value::Null, |mut row| row["data"].take())
    }

    /// The alt text of an image, who wrote it, and why the AI did not.
    async fn alt_text(&self, media: &str) -> (String, String, Value) {
        let data = self.data(media).await;
        let text = |field: &str| data[field].as_str().unwrap().to_owned();
        (
            text("alt_text"),
            text("alt_source"),
            data["alt_problem"].clone(),
        )
    }

    async fn save_alt_text(&self, media: &str, post: &str, base: &str, text: &str) -> Value {
        self.push(json!({
            "id": id(), "type": "save_alt_text", "media": media, "post": post, "base": base, "text": text,
        }))
        .await
        .0
    }

    /// A post with an uploaded image. Returns their ids.
    async fn post_with_image(&self) -> (String, String) {
        let (post, image) = (id(), id());
        upload_png(self, &image).await;
        let segment = json!({ "id": post, "text": "My cat", "media_ids": [image] });
        let (error, _) = self.push(save(&post, &[], &[segment])).await;
        assert_eq!(error, Value::Null);
        (post, image)
    }
}

/// Waits until a condition is met.
async fn until(what: &str, condition: impl Fn() -> bool) {
    for _ in 0..500 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("this did not happen: {what}");
}

/// Whether a program whose id is in a text still runs.
fn is_running(pid: &str) -> bool {
    let pid = Pid::from_raw(pid.trim().parse().unwrap()).unwrap();
    test_kill_process(pid).is_ok()
}

/// Starts a helper that outlives its parent, and hangs.
const HANGS_WITH_HELPER: &str = "sleep 60 & echo $! >\"$0.helper\"; echo $$ >\"$0.pid\"; wait";

#[tokio::test]
async fn only_what_can_be_used_is_offered() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let status = browser.ai().await;
    for provider in status["providers"].as_array().unwrap() {
        assert_eq!(provider["is_installed"], false);
        assert_eq!(provider["models"], json!([]));
        let problem = provider["problem"].as_str().unwrap();
        assert!(problem.contains("not on the server"), "{problem}");
    }
    assert_eq!(status["automatic"], Value::Null);

    server.install_claude(SUBSCRIPTION, "");
    let claude = json!({
        "name": "Claude", "is_installed": true, "problem": null,
        "models": [
            { "id": "claude/opus", "name": "Opus" },
            { "id": "claude/sonnet", "name": "Sonnet" },
        ],
    });
    let status = browser.ai().await;
    assert_eq!(status["providers"][0], claude);
    assert_eq!(status["automatic"], "claude/sonnet");

    server.install_claude(r#"{"apiProvider":"firstParty","tokenSource":"none"}"#, "");
    server.install("codex", &codex("Logged in using ChatGPT", ""));
    let status = browser.ai().await;
    assert_eq!(status["automatic"], "codex/luna");
    assert_eq!(
        status["providers"][1]["models"],
        json!([{ "id": "codex/luna", "name": "Luna" }])
    );
    let problem = status["providers"][0]["problem"].as_str().unwrap();
    assert!(problem.contains("“claude auth login”"), "{problem}");
}

#[tokio::test]
async fn an_api_key_is_never_used() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    for account in [
        r#"{"apiProvider":"firstParty","subscriptionType":"Plan","apiKeySource":"ANTHROPIC_API_KEY"}"#,
        r#"{"apiProvider":"bedrock","subscriptionType":"Plan"}"#,
        "{}",
    ] {
        server.install_claude(account, &says("expensive"));
        let last = browser.edit("Hi", "claude/sonnet").await;
        let problem = last["problem"].as_str().unwrap();
        assert!(problem.contains("only uses a subscription"), "{last}");
    }
    assert_eq!(server.runs(), 0);

    let ran = "echo run >>\"$0.runs\"";
    server.install("codex", &codex("Logged in using an API key - sk-***", ran));
    let last = browser.edit("Hi", "codex/luna").await;
    let problem = last["problem"].as_str().unwrap();
    assert!(problem.contains("only uses a subscription"), "{last}");
    assert!(!problem.contains("sk-"), "{last}");

    // The program found a key only after the handshake.
    let key = READY.replace("none", "ANTHROPIC_API_KEY");
    server.install_claude(SUBSCRIPTION, &format!("echo '{key}'; {}", says("late")));
    let last = browser.edit("Hi", "claude/sonnet").await;
    assert_eq!(last["state"], "failed");
    assert_eq!(server.left("codex.runs"), "");
}

#[tokio::test]
async fn claude_gets_the_post_and_nothing_else() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says("Hello @friend, it costs $5"));
    let post = "\n Helo @friend, it costs $5\n\n";
    let request = json!({
        "instruction": "Fix it", "post": post, "max_characters": 280, "model": "claude/opus",
    });
    let last = browser.ask(request).await.last().await;
    // The space around the text is not the AI's to change.
    let text = "\n Hello @friend, it costs $5\n\n";
    assert_eq!(last, json!({ "state": "done", "text": text }));

    let prompt: Value = serde_json::from_str(&server.left("claude.prompt")).unwrap();
    let message = prompt["message"]["content"][0]["text"].as_str().unwrap();
    // `claude` would replace `@friend` with the content of a file of that name.
    assert!(!message.contains('@'), "{message}");
    assert_eq!(
        serde_json::from_str::<Value>(message).unwrap(),
        json!({ "instruction": "Fix it", "post": post, "max_characters": 280 })
    );

    let args = server.left("claude.args");
    for arg in [
        "--tools=",
        "--strict-mcp-config",
        "--setting-sources=",
        "--disable-slash-commands",
        "--no-session-persistence",
        "--model=opus",
    ] {
        assert!(args.lines().any(|line| line == arg), "{arg}: {args}");
    }
    assert!(!args.contains("friend"), "{args}");

    let environment = server.left("claude.env");
    assert!(environment.contains("CLAUDE_CODE_DISABLE_ATTACHMENTS=1\n"));
    assert!(environment.contains("CLAUDE_CODE_DISABLE_ENVIRONMENT_INFO=1\n"));
    // Cargo sets some for the tests, which stand for those that must not get through.
    assert!(std::env::vars().any(|(name, _)| name.starts_with("CARGO")));
    for name in environment
        .lines()
        .filter_map(|line| Some(line.split_once('=')?.0))
    {
        assert!(!name.starts_with("CARGO"), "{name}");
        assert!(!name.starts_with("ANTHROPIC"), "{name}");
    }

    // An empty directory, which is gone after the run.
    assert_eq!(server.left("claude.files"), "");
    let dir = server.left("claude.dir");
    assert!(dir.contains("piggy-ai-"), "{dir}");
    until("the directory is deleted", || {
        !Path::new(dir.trim()).exists()
    })
    .await;
}

#[tokio::test]
async fn codex_runs_with_the_sign_in_that_was_checked() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let stores = |file: &str, keyring: &str| {
        let status = format!(
            "'login status') case $3 in *file*) {file} ;; *keyring*) {keyring} ;; *) exit 9 ;; esac ;;
            'other status')"
        );
        let exec = format!(
            "printf '%s\\n' \"$@\" >\"$0.args\"; {}",
            codex_says("Hello")
        );
        let script = codex("", &exec).replacen("'login status')", &status, 1);
        server.install("codex", &script);
    };
    let plan = "echo 'Logged in using ChatGPT'";
    let key = "echo 'Logged in using an API key - sk-***'";
    let nothing = "echo 'Not logged in' >&2; exit 1";
    let broken = "echo 'no such thing' >&2; exit 1";

    for (file, keyring, used) in [(plan, key, "file"), (nothing, plan, "keyring")] {
        stores(file, keyring);
        assert_eq!(browser.edit("Helo", "codex/luna").await["text"], "Hello");
        let args = server.left("codex.args");
        let store = format!("--config=cli_auth_credentials_store=\"{used}\"\n");
        assert!(args.contains(&store), "{args}");
    }
    for (file, keyring, expected) in [
        (key, plan, "only uses a subscription"),
        (nothing, key, "only uses a subscription"),
        (nothing, broken, "signed out"),
        (broken, plan, "no such thing"),
    ] {
        stores(file, keyring);
        let last = browser.edit("Helo", "codex/luna").await;
        let problem = last["problem"].as_str().unwrap();
        assert!(problem.contains(expected), "{expected}: {problem}");
    }
}

#[tokio::test]
async fn codex_checks_the_sign_in_right_before_the_run() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    // The owner signs in with an API key while Piggy prepares the run.
    let script = codex("Logged in using ChatGPT", &codex_says("Hello"))
        .replace("'features list')", "'features list') echo >\"$0.key\";")
        .replace(
            "'login status')",
            "'login status') [ ! -e \"$0.key\" ] || echo 'Logged in using an API key' >&2; [ -e \"$0.key\" ] ||",
        );
    server.install("codex", &script);
    let last = browser.edit("Helo", "codex/luna").await;
    assert!(
        last["problem"].as_str().unwrap().contains("API key"),
        "{last}"
    );
    assert_eq!(server.left("codex.input"), "");
}

#[tokio::test]
async fn codex_gets_no_tools() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let keep = "printf '%s\\n' \"$@\" >\"$0.args\"
        for arg in \"$@\"; do case $arg in
            --config=model_catalog_json=*) file=${arg#*json=\\\"}; cat \"${file%\\\"}\" >\"$0.catalog\" ;;
        esac; done; ";
    let script = codex(
        "Logged in using ChatGPT",
        &format!("{keep}{}", codex_says("Hello")),
    );
    server.install("codex", &script);
    let last = browser.edit("Helo $skill", "codex/luna").await;
    assert_eq!(last, json!({ "state": "done", "text": "Hello" }));
    assert!(!server.left("codex.input").contains('$'));

    let args = server.left("codex.args");
    // Also features that are off, because the owner's own configuration may be why.
    let disabled: BTreeSet<&str> = args
        .lines()
        .filter_map(|arg| arg.strip_prefix("--disable="))
        .collect();
    assert_eq!(disabled, BTreeSet::from(["new_tool", "shell_tool"]));
    for arg in [
        "--ephemeral",
        "--ignore-user-config",
        "--sandbox=read-only",
        "--web-search=disabled",
        "--config=model_provider=\"openai\"",
        "--config=include_environment_context=false",
        "--config=include_permissions_instructions=false",
        "--config=project_doc_max_bytes=0",
        "--config=skills.include_instructions=false",
        "--config=tools.experimental_request_user_input.enabled=false",
    ] {
        assert!(args.lines().any(|line| line == arg), "{arg}: {args}");
    }

    let catalog: Value = serde_json::from_str(&server.left("codex.catalog")).unwrap();
    let [model] = catalog["models"].as_array().unwrap().as_slice() else {
        panic!("{catalog}");
    };
    assert_eq!(model["shell_type"], "disabled");
    assert_eq!(model["tool_mode"], Value::Null);
    assert_eq!(model["context_window"], 1000);
}

#[tokio::test]
async fn a_program_that_has_tools_anyway_is_stopped() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let with_tool = READY.replace("[\"Str", "[\"Read\",\"Str");
    let with_mcp = READY.replace(
        "\"mcp_servers\":[]",
        "\"mcp_servers\":[{\"name\":\"mail\"}]",
    );
    for init in [&with_tool, &with_mcp] {
        assert_ne!(init, READY);
        server.install_claude(SUBSCRIPTION, &format!("echo '{init}'; {}", says("Hi")));
        let last = browser.edit("Hi", "claude/sonnet").await;
        let problem = last["problem"].as_str().unwrap();
        assert!(problem.contains("access to the server"), "{last}");
    }
    // Nor does it get away with hiding what it has.
    let answer = says("Hi").replace(READY, "");
    server.install_claude(SUBSCRIPTION, &answer);
    let last = browser.edit("Hi", "claude/sonnet").await;
    assert_eq!(last["state"], "failed");

    let command = r#"{"type":"item.started","item":{"type":"command_execution"}}"#;
    let exec = format!("echo '{command}'; {}", codex_says("Hi"));
    server.install("codex", &codex("Logged in using ChatGPT", &exec));
    let last = browser.edit("Hi", "codex/luna").await;
    let problem = last["problem"].as_str().unwrap();
    assert!(problem.contains("access to the server"), "{last}");
}

#[tokio::test]
async fn an_answer_cannot_have_the_address_of_the_owner() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let account = SUBSCRIPTION.replace('{', r#"{"email":"owner@example.com","#);
    // Also if the model copies how the prompt writes an @.
    for answer in [r"Ask owner\\u0040example.com", "Ask Owner@example.com"] {
        server.install_claude(&account, &says("?").replace('?', answer));
        let last = browser.edit("Ask me", "claude/sonnet").await;
        let problem = last["problem"].as_str().unwrap();
        assert!(problem.contains("your account"), "{last}");
    }
    let (_, image) = browser.post_with_image().await;
    server.write_alt_texts().await;
    assert_eq!(browser.alt_text(&image).await.0, "");

    // Unless the author wrote it.
    let last = browser.edit("Ask owner@example.com", "claude/sonnet").await;
    assert_eq!(last["text"], "Ask Owner@example.com");
}

#[tokio::test]
async fn failures_are_explained() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let limit = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected"}}"#;
    let failed = r#"{"type":"result","is_error":true,"result":"Oh no","api_error_status":500}"#;
    let expired = r#"{"type":"result","is_error":true,"result":"Expired","api_error_status":401}"#;
    for (answer, expected) in [
        (format!("echo '{limit}'; echo '{failed}'"), "usage limit"),
        (format!("echo '{failed}'"), "Claude did not work: Oh no"),
        (format!("echo '{expired}'"), "signed out"),
        ("echo 'no network' >&2; exit 1".into(), "no network"),
        ("exit 0".into(), "no answer that Piggy understands"),
        (says("  "), "no answer that Piggy understands"),
        (
            says(&"a".repeat(100_001)),
            "no answer that Piggy understands",
        ),
        // More than any answer.
        ("head -c 9000000 /dev/zero | tr '\\0' a".into(), "no answer"),
    ] {
        server.install_claude(SUBSCRIPTION, &answer);
        let last = browser.edit("Hi", "claude/sonnet").await;
        let problem = last["problem"].as_str().unwrap();
        assert!(problem.contains(expected), "{expected}: {problem}");
    }
    let last = browser.edit("Hi", "claude/gone").await;
    assert!(last["problem"].as_str().unwrap().contains("chosen model"));
    let last = browser.edit("Hi", "other/model").await;
    assert!(last["problem"].as_str().unwrap().contains("chosen model"));

    for (error, expected) in [
        ("You have hit your usage limit.", "usage limit"),
        ("Please log out and sign in again.", "signed out"),
        ("Out of cheese", "Codex did not work: Out of cheese"),
    ] {
        let event = json!({ "type": "turn.failed", "error": { "message": error } });
        let exec = format!("echo '{event}'; exit 1");
        server.install("codex", &codex("Logged in using ChatGPT", &exec));
        let last = browser.edit("Hi", "codex/luna").await;
        let problem = last["problem"].as_str().unwrap();
        assert!(problem.contains(expected), "{expected}: {problem}");
    }
}

#[tokio::test]
async fn texts_that_are_too_long_are_refused() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let long = "a".repeat(20_001);
    for (instruction, post) in [("Fix it", &*long), (&*long, "Hi"), ("Fix it", " \n")] {
        let body = json!({ "instruction": instruction, "post": post }).to_string();
        let response = browser.send(Method::POST, "/api/ai/edit", body).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
    for (method, path) in [
        (Method::GET, "/api/ai"),
        (Method::POST, "/api/ai/edit"),
        (Method::POST, "/api/ai/alt-text"),
    ] {
        let response = server.browser("").send(method, path, "{}").await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
}

#[tokio::test]
async fn runs_wait_for_each_other() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let wait = "while [ ! -e \"$0.go\" ]; do sleep 0.02; done; ";
    server.install_claude(SUBSCRIPTION, &format!("{wait}{}", says("Hello")));
    let request = json!({ "instruction": "Fix it", "post": "Helo", "model": "claude/sonnet" });
    let mut first = browser.ask(request.clone()).await;
    assert_eq!(first.state().await, "running");
    let mut second = browser.ask(request.clone()).await;
    assert_eq!(second.state().await, "queued");
    let mut canceled = browser.ask(request.clone()).await;
    assert_eq!(canceled.state().await, "queued");
    drop(canceled);

    let first_ends = async {
        let last = first.last().await;
        assert_eq!(last["text"], "Hello");
        server.runs()
    };
    let go = async {
        until("the first one runs", || server.runs() == 1).await;
        // A check waits too. The second run gets the time to start too early.
        let check = tokio::time::timeout(Duration::from_millis(100), browser.ai()).await;
        assert!(check.is_err(), "{check:?}");
        fs::write(server.program("claude.go"), "").unwrap();
    };
    let (runs, (), last) = tokio::join!(first_ends, go, second.last());
    assert_eq!(runs, 1);
    assert_eq!(last["text"], "Hello");
    assert_eq!(server.runs(), 2);
}

#[tokio::test]
async fn a_new_password_ends_the_runs_of_other_browsers() {
    let server = Server::new();
    server.install_claude(SUBSCRIPTION, HANGS_WITH_HELPER);
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    let request = json!({ "instruction": "Fix it", "post": "Helo", "model": "claude/sonnet" });
    let mut running = phone.ask(request.clone()).await;
    assert_eq!(running.state().await, "running");
    let mut queued = phone.ask(request.clone()).await;
    assert_eq!(queued.state().await, "queued");
    let (send, late) = phone.send_late("/api/ai/edit").await;
    let change = async {
        until("the program runs", || !server.left("claude.pid").is_empty()).await;
        laptop.change_password(PASSWORD, NEW_PASSWORD).await
    };
    let (end, response) = tokio::join!(running.next(), change);
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(end, None);
    drop(running);
    let pid = server.left("claude.pid");
    until("it is stopped", || !is_running(&pid)).await;

    server.install_claude(SUBSCRIPTION, &says("Hello"));
    send.send(Ok(request.to_string())).unwrap();
    let late = Events(late.await.into_body().into_data_stream());
    for events in [queued, late] {
        assert_eq!(events.last().await, Value::Null);
    }
    assert_eq!(server.runs(), 1);
    assert_eq!(laptop.edit("Helo", "").await["text"], "Hello");
}

#[tokio::test]
async fn canceling_stops_the_program_and_what_it_started() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    // It does not stop when it is asked to.
    let stubborn = format!("trap '' TERM; {HANGS_WITH_HELPER}; sleep 60");
    server.install_claude(SUBSCRIPTION, &stubborn);
    let request = json!({ "instruction": "Fix it", "post": "Helo", "model": "claude/sonnet" });
    let mut events = browser.ask(request).await;
    assert_eq!(events.state().await, "running");
    let next = tokio::time::timeout(Duration::from_millis(500), events.next()).await;
    assert!(next.is_err(), "{next:?}");
    let pids = [server.left("claude.helper"), server.left("claude.pid")];
    assert!(pids.iter().all(|pid| is_running(pid)));

    drop(events);
    until("both are stopped", || {
        !pids.iter().any(|pid| is_running(pid))
    })
    .await;
    // The next run gets its turn.
    server.install_claude(SUBSCRIPTION, &says("Hello"));
    assert_eq!(browser.edit("Helo", "").await["text"], "Hello");
}

#[tokio::test]
async fn a_program_starts_only_after_the_last_one_has_ended() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    // It is signed out, and slow to stop.
    let slow = "trap 'sleep 0.3; rm \"$0.here\"; exit' TERM; echo >\"$0.here\"; ";
    server.install_claude("{\"apiProvider\":\"firstParty\"}", "");
    let script = server
        .left("claude.sh")
        .replace("read -r prompt || exit 0", "while :; do sleep 0.1; done");
    server.install("claude", &format!("{slow}{script}"));
    let alone = "[ -e \"${0%codex}claude.here\" ] && echo two >>\"$0.two\"; ";
    let script = codex("Logged in using ChatGPT", &codex_says("Hello"));
    server.install("codex", &format!("{alone}{script}"));
    assert_eq!(browser.edit("Helo", "").await["text"], "Hello");
    assert_eq!(server.left("codex.two"), "");
}

#[tokio::test]
async fn a_run_that_takes_too_long_is_stopped() {
    let data_dir = tempfile::tempdir().unwrap();
    let server = Server::open(data_dir, ORIGIN, services(), Duration::from_millis(500));
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, HANGS_WITH_HELPER);
    let last = browser.edit("Hi", "claude/sonnet").await;
    assert_eq!(last["problem"], "Claude took too long to answer.");
    let helper = server.left("claude.helper");
    until("the helper is stopped", || !is_running(&helper)).await;
}

#[test]
fn nothing_stays_behind_when_the_server_stops() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let helper = runtime.block_on(async {
        let server = Server::new();
        let browser = Browser::first(&server).await;
        server.install_claude(SUBSCRIPTION, HANGS_WITH_HELPER);
        let request = json!({ "instruction": "Fix it", "post": "Helo", "model": "claude/sonnet" });
        let mut events = browser.ask(request).await;
        assert_eq!(events.state().await, "running");
        let started = async { events.next().await };
        let stop = async {
            until("the helper runs", || {
                server.left("claude.helper").ends_with('\n')
            })
            .await;
            // Ends the event stream, as `serve` does.
            server.app.latest_seq.send_replace(None);
        };
        assert_eq!(tokio::join!(started, stop).0, None);
        server.left("claude.helper")
    });
    drop(runtime);
    for _ in 0..200 {
        if !is_running(&helper) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the helper still runs");
}

#[tokio::test]
async fn the_ai_describes_an_image_that_has_no_alt_text() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says(" A cat on a sofa.\n"));
    let (_, image) = browser.post_with_image().await;
    let pending = ("".into(), "pending".into(), Value::Null);
    assert_eq!(browser.alt_text(&image).await, pending);

    server.write_alt_texts().await;
    let written = ("A cat on a sofa.".into(), "ai".into(), Value::Null);
    assert_eq!(browser.alt_text(&image).await, written);
    let prompt: Value = serde_json::from_str(&server.left("claude.prompt")).unwrap();
    let [picture, text] = prompt["message"]["content"].as_array().unwrap().as_slice() else {
        panic!("{prompt}");
    };
    assert_eq!(picture["source"]["media_type"], "image/png");
    assert!(
        picture["source"]["data"]
            .as_str()
            .unwrap()
            .starts_with("iVBORw0KGgo")
    );
    assert_eq!(text["text"], r#"{"post":"My cat"}"#);

    // Once more, because the user asked for it. The old text stays until then.
    server.install_claude(SUBSCRIPTION, &says("A black cat."));
    let response = browser.write_alt_text(&image).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let pending = ("A cat on a sofa.".into(), "pending".into(), Value::Null);
    assert_eq!(browser.alt_text(&image).await, pending);
    server.write_alt_texts().await;
    assert_eq!(browser.alt_text(&image).await.0, "A black cat.");
}

#[tokio::test]
async fn codex_describes_images_too() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let keep = "printf '%s\\n' \"$@\" >\"$0.args\"; ";
    let exec = format!("{keep}{}", codex_says("A cat."));
    server.install("codex", &codex("Logged in using ChatGPT", &exec));
    let (_, image) = browser.post_with_image().await;
    server.write_alt_texts().await;
    assert_eq!(browser.alt_text(&image).await.0, "A cat.");
    let path = server.media_dir().join(&image);
    let arg = format!("--image={}\n", path.display());
    assert!(server.left("codex.args").contains(&arg));
}

#[tokio::test]
async fn an_image_that_is_too_large_is_not_described() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    for size in [
        "size = 50000001",
        "width = 8001, height = 8000",
        // Any file can say that it is this large.
        "width = 4294967295, height = 4294967295",
        "width = NULL, height = NULL",
    ] {
        let (_, image) = browser.post_with_image().await;
        let sql = format!("UPDATE media SET {size} WHERE alt_source = 'pending'");
        let change = move |conn: &Connection| conn.execute(&sql, ());
        server.app.write(change).await.unwrap();
        server.write_alt_texts().await;
        let (_, source, problem) = browser.alt_text(&image).await;
        assert_eq!(source, "none");
        assert!(problem.as_str().unwrap().contains("too large"), "{problem}");
    }
    assert_eq!(server.runs(), 0);
}

#[tokio::test]
async fn an_alt_text_that_is_too_long_ends_before_the_character_that_does_not_fit() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let cats = "a".repeat(999);
    // The platforms count this cat as two.
    server.install_claude(SUBSCRIPTION, &says(&format!("{cats}🐈a")));
    let (_, image) = browser.post_with_image().await;
    server.write_alt_texts().await;
    assert_eq!(browser.alt_text(&image).await.0, cats);
}

#[tokio::test]
async fn an_alt_text_of_the_user_always_wins() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let by_user = |text: &str| (text.to_owned(), "user".to_owned(), Value::Null);

    // Before the AI starts.
    let (post, image) = laptop.post_with_image().await;
    laptop.save_alt_text(&image, &post, "", "Tom").await;
    server.write_alt_texts().await;
    assert_eq!(server.runs(), 0);
    assert_eq!(laptop.alt_text(&image).await, by_user("Tom"));
    let response = laptop.write_alt_text(&image).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);

    // While it works.
    let wait = "while [ ! -e \"$0.go\" ]; do sleep 0.02; done; ";
    server.install_claude(SUBSCRIPTION, &format!("{wait}{}", says("A cat.")));
    let (post, image) = laptop.post_with_image().await;
    let ((), ()) = tokio::join!(server.write_alt_texts(), async {
        until("the AI works", || server.runs() == 1).await;
        laptop.save_alt_text(&image, &post, "", "Tom").await;
        fs::write(server.program("claude.go"), "").unwrap();
    });
    assert_eq!(laptop.alt_text(&image).await, by_user("Tom"));

    // After it, on a phone that was offline and never saw what the AI wrote.
    let (post, image) = laptop.post_with_image().await;
    server.write_alt_texts().await;
    assert_eq!(laptop.alt_text(&image).await.0, "A cat.");
    phone.save_alt_text(&image, &post, "", "Tom").await;
    assert_eq!(laptop.alt_text(&image).await, by_user("Tom"));
    // The text of the AI is not worth a copy.
    assert_eq!(laptop.data(&post).await["copies"], json!([]));

    // Also if both wrote the same, and the post was deleted in the meantime.
    let (post, image) = laptop.post_with_image().await;
    server.write_alt_texts().await;
    let segments = laptop.data(&post).await["segments"].clone();
    laptop
        .push(delete(&post, segments.as_array().unwrap()))
        .await;
    assert_ne!(laptop.data(&post).await["deleted_at"], Value::Null);
    phone.save_alt_text(&image, &post, "", "A cat.").await;
    assert_eq!(laptop.alt_text(&image).await, by_user("A cat."));
    assert_eq!(laptop.data(&post).await["deleted_at"], Value::Null);

    // Two texts of the user are both kept.
    let (post, image) = laptop.post_with_image().await;
    server.write_alt_texts().await;
    phone.save_alt_text(&image, &post, "", "Tom").await;
    laptop.save_alt_text(&image, &post, "A cat.", "Tim").await;
    assert_eq!(laptop.alt_text(&image).await, by_user("Tom"));
    assert_eq!(laptop.data(&post).await["copies"][0]["text"], "Tim");
}

#[tokio::test]
async fn an_alt_text_that_the_user_cleared_stays_empty() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let (post, image) = browser.post_with_image().await;
    server.write_alt_texts().await;
    // Leaving the field without a change does not make it the user's.
    browser
        .save_alt_text(&image, &post, "A cat.", "A cat.")
        .await;
    assert_eq!(browser.alt_text(&image).await.1, "ai");

    browser.save_alt_text(&image, &post, "A cat.", "").await;
    server.write_alt_texts().await;
    let cleared = (String::new(), "user".into(), Value::Null);
    assert_eq!(browser.alt_text(&image).await, cleared);
    // Unless the user asks for one.
    let response = browser.write_alt_text(&image).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    server.write_alt_texts().await;
    assert_eq!(browser.alt_text(&image).await.1, "ai");
}

#[tokio::test]
async fn an_unseen_text_of_the_ai_does_not_keep_an_image_or_a_post() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let (post, image) = browser.post_with_image().await;
    server.write_alt_texts().await;
    let segments = [json!({ "id": post, "text": "My cat", "media_ids": [image] })];
    let mut mutation = delete(&post, &segments);
    // What the user saw when they deleted the post.
    mutation["alt_texts"] = json!({ image: "" });
    browser.push(mutation).await;
    assert_ne!(browser.data(&post).await["deleted_at"], Value::Null);
}

#[tokio::test]
async fn the_next_image_waits_only_if_it_would_not_fail_the_same_way() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let (_, before) = browser.post_with_image().await;
    let nothing = (String::new(), "none".into(), Value::Null);
    assert_eq!(browser.alt_text(&before).await, nothing);

    let limit = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected"}}"#;
    let failed = r#"{"type":"result","is_error":true,"result":"Oh no"}"#;
    for (answer, expected, runs) in [
        (format!("echo '{limit}'; echo '{failed}'"), "usage limit", 1),
        (format!("echo '{failed}'"), "Oh no", 3),
    ] {
        server.install_claude(SUBSCRIPTION, &answer);
        let (_, first) = browser.post_with_image().await;
        let (_, second) = browser.post_with_image().await;
        server.write_alt_texts().await;
        for image in [first, second] {
            let (text, source, problem) = browser.alt_text(&image).await;
            assert_eq!((&*text, &*source), ("", "none"));
            assert!(problem.as_str().unwrap().contains(expected), "{problem}");
        }
        assert_eq!(server.runs(), runs);
    }
}

#[tokio::test]
async fn the_others_are_not_given_up_if_the_user_chose_another_model() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let limit = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected"}}"#;
    let failed = r#"{"type":"result","is_error":true,"result":"Oh no"}"#;
    let wait = "while [ ! -e \"$0.go\" ]; do sleep 0.02; done; ";
    server.install_claude(
        SUBSCRIPTION,
        &format!("{wait}echo '{limit}'; echo '{failed}'"),
    );
    let script = codex("Logged in using ChatGPT", &codex_says("A dog."));
    server.install("codex", &script);
    let (_, first) = browser.post_with_image().await;
    let (_, second) = browser.post_with_image().await;
    let ((), ()) = tokio::join!(server.write_alt_texts(), async {
        until("the AI works", || server.runs() == 1).await;
        let change = json!({ "id": id(), "type": "save_ai_settings", "model": "codex/luna" });
        browser.push(change).await;
        fs::write(server.program("claude.go"), "").unwrap();
    });
    assert_eq!(browser.alt_text(&first).await.1, "none");
    assert_eq!(browser.alt_text(&second).await.0, "A dog.");
}

#[tokio::test]
async fn an_old_run_does_not_answer_a_newer_request() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let wait = "while [ ! -e \"$0.go\" ]; do sleep 0.02; done; ";
    server.install_claude(SUBSCRIPTION, &format!("{wait}{}", says("A cat.")));
    let script = codex("Logged in using ChatGPT", &codex_says("A dog."));
    server.install("codex", &script);
    let (post, image) = browser.post_with_image().await;
    browser.write_alt_text(&image).await;
    let ((), ()) = tokio::join!(server.write_alt_texts(), async {
        until("the AI works", || server.runs() == 1).await;
        browser.save_alt_text(&image, &post, "", "Tom").await;
        browser.save_alt_text(&image, &post, "Tom", "").await;
        let change = json!({ "id": id(), "type": "save_ai_settings", "model": "codex/luna" });
        browser.push(change).await;
        browser.write_alt_text(&image).await;
        fs::write(server.program("claude.go"), "").unwrap();
    });
    assert_eq!(browser.alt_text(&image).await.0, "A dog.");
}

#[tokio::test]
async fn a_problem_that_may_be_over_soon_does_not_end_all_that_wait() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude("{\"apiProvider\":\"firstParty\"}", "");
    // It fails once.
    let script = codex("Logged in using ChatGPT", &codex_says("A dog."));
    let fails = "[ -e \"$0.ok\" ] || { echo >\"$0.ok\"; echo 'Oh no' >&2; exit 1; }; ";
    server.install("codex", &format!("{fails}{script}"));
    let (_, first) = browser.post_with_image().await;
    let (_, second) = browser.post_with_image().await;
    server.write_alt_texts().await;
    let (_, _, problem) = browser.alt_text(&first).await;
    assert!(problem.as_str().unwrap().contains("Oh no"), "{problem}");
    assert_eq!(browser.alt_text(&second).await.0, "A dog.");
}

#[tokio::test]
async fn a_text_of_the_ai_stays_if_it_cannot_write_another_one() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let (_, image) = browser.post_with_image().await;
    server.write_alt_texts().await;
    server.install_claude("{\"apiProvider\":\"firstParty\"}", "");
    browser.write_alt_text(&image).await;
    server.write_alt_texts().await;
    let (text, source, problem) = browser.alt_text(&image).await;
    assert_eq!((&*text, &*source), ("A cat.", "ai"));
    assert!(problem.as_str().unwrap().contains("signed"), "{problem}");
}

/// Lets the server work until the AI has described an image.
async fn until_described(browser: &Browser<'_>, image: &str) {
    let described = async {
        while browser.alt_text(image).await.1 != "ai" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        () = alt_text::work(&browser.server.app) => {}
        result = tokio::time::timeout(MAX_RUN, described) => result.unwrap(),
    }
}

#[tokio::test]
async fn an_image_that_waited_when_the_server_stopped_is_described_after_the_start() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let (_, image) = browser.post_with_image().await;
    browser.write_alt_text(&image).await;
    let cookie = browser.cookie;

    let server = server.restart();
    let browser = server.browser(&cookie);
    browser.catch_up().await;
    until_described(&browser, &image).await;
}

/// Publishes a post for X with the alt text that the browser showed, and returns what became of it.
async fn publish_seen(
    browser: &Browser<'_>,
    post: &str,
    image: &str,
    alt_text: &str,
    at: Option<i64>,
) -> Value {
    let x = browser.channel("twitter").await;
    let mut request = publish(post, "Look", at, &[&x]);
    request["deliveries"][0]["segments"][0]["media"] =
        json!([{ "id": image, "alt_text": alt_text }]);
    assert_eq!(browser.push(request).await.0, Value::Null);
    browser.delivery(post, &x).await.unwrap()
}

const TOO_LATE: &str = "The post was on its way before the AI had written an alt text.";

#[tokio::test]
async fn what_the_ai_writes_after_the_user_pressed_publish_does_not_go_out() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.publisher();
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let x = browser.channel("twitter").await;
    let image = id();
    upload_png(&browser, &image).await;
    let (post, _) = browser.draft_with(&image, "", &[&x]).await;

    // The browser did not know about the text yet.
    server.write_alt_texts().await;
    assert_eq!(browser.alt_text(&image).await.0, "A cat.");
    let delivery = publish_seen(&browser, &post, &image, "", None).await;
    assert_eq!(delivery["error"], Value::Null);
    let sent = json!([{ "id": image, "alt_text": "" }]);
    let delivery = browser.wait(&post, &x, "scheduled").await;
    assert_eq!(delivery["content"]["segments"][0]["media"], sent);
    // Otherwise the draft would not be what went out.
    let dropped = ("".into(), "none".into(), TOO_LATE.into());
    assert_eq!(browser.alt_text(&image).await, dropped);

    // The user saw this one, and asked for another one that is not there yet.
    let image = id();
    upload_png(&browser, &image).await;
    let (post, _) = browser.draft_with(&image, "", &[&x]).await;
    server.write_alt_texts().await;
    browser.write_alt_text(&image).await;
    publish_seen(&browser, &post, &image, "A cat.", None).await;
    let delivery = browser.wait(&post, &x, "scheduled").await;
    let sent = json!([{ "id": image, "alt_text": "A cat." }]);
    assert_eq!(delivery["content"]["segments"][0]["media"], sent);
    let kept = ("A cat.".into(), "ai".into(), Value::Null);
    assert_eq!(browser.alt_text(&image).await, kept);
}

#[tokio::test]
async fn the_draft_gets_the_alt_text_that_goes_out() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let x = browser.channel("twitter").await;
    let image = id();
    upload_png(&browser, &image).await;
    let (post, _) = browser.draft_with(&image, "", &[&x]).await;
    server.write_alt_texts().await;
    publish_seen(&browser, &post, &image, "", later()).await;
    browser.unschedule(&post, &x).await;
    assert_eq!(browser.alt_text(&image).await.0, "");
    // Another device still shows the text that is gone here.
    let delivery = publish_seen(&browser, &post, &image, "A cat.", later()).await;
    assert_eq!(delivery["state"], "pending");
    let restored = ("A cat.".into(), "ai".into(), Value::Null);
    assert_eq!(browser.alt_text(&image).await, restored);
}

#[tokio::test]
async fn a_restored_backup_does_not_bring_back_an_alt_text_that_did_not_go_out() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let x = browser.channel("twitter").await;
    let cookie = browser.cookie.clone();
    let mut posts = Vec::new();
    for _ in 0..2 {
        let image = id();
        upload_png(&browser, &image).await;
        let (post, _) = browser.draft_with(&image, "", &[&x]).await;
        posts.push((post, image));
    }
    server.write_alt_texts().await;
    // The user asked for another text for the second one.
    browser.write_alt_text(&posts[1].1).await;
    let backup = server.back_up().await;
    for (post, image) in &posts {
        publish_seen(&browser, post, image, "", later()).await;
    }
    let known = browser.rows("delivery").await;

    let server = server.restore(backup, &fake);
    let browser = server.browser(&cookie);
    for (id, delivery) in known {
        browser.restore(&id, delivery, 0).await;
    }
    server.write_alt_texts().await;
    let dropped = ("".into(), "none".into(), TOO_LATE.into());
    for (post, image) in &posts {
        assert_eq!(browser.alt_text(image).await, dropped);
        // Another browser does not know yet that the text is gone.
        let old = with_id(json!({
            "type": "save_alt_text", "media": image, "post": post, "base": "", "text": "A cat.",
            "by_ai": true,
        }));
        browser.push(old).await;
        assert_eq!(browser.alt_text(image).await, dropped);
    }
}

#[tokio::test]
async fn what_the_user_did_to_an_alt_text_of_the_ai_has_to_be_seen() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let x = browser.channel("twitter").await;
    for text in ["", "Tom"] {
        let image = id();
        upload_png(&browser, &image).await;
        let (post, _) = browser.draft_with(&image, "", &[&x]).await;
        server.write_alt_texts().await;
        // On another device.
        browser.save_alt_text(&image, &post, "A cat.", text).await;
        let delivery = publish_seen(&browser, &post, &image, "A cat.", None).await;
        assert_eq!(delivery["state"], "failed");
        assert_eq!(browser.alt_text(&image).await.0, text);
    }
}

#[tokio::test]
async fn the_ai_leaves_a_post_alone_that_is_on_its_way() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    let wait = "while [ ! -e \"$0.go\" ]; do sleep 0.02; done; ";
    server.install_claude(SUBSCRIPTION, &format!("{wait}{}", says("A cat.")));
    let x = browser.channel("twitter").await;
    let (image, other) = (id(), id());
    upload_png(&browser, &image).await;
    upload_png(&browser, &other).await;
    let (post, _) = browser.draft_with(&image, "", &[&x]).await;
    // Only another channel has this one, which does not get the post.
    let own = json!([{ "id": id(), "text": "Own", "media_ids": [other] }]);
    let variant = json!({
        "type": "save_variant", "post": post, "channel": id(), "base": null, "segments": own,
    });
    browser.push(with_id(variant)).await;

    // The AI works on the first image, and the second one waits.
    let ((), ()) = tokio::join!(server.write_alt_texts(), async {
        until("the AI works", || server.runs() == 1).await;
        publish_seen(&browser, &post, &image, "", later()).await;
        fs::write(server.program("claude.go"), "").unwrap();
    });
    let nothing = ("".into(), "none".into(), TOO_LATE.into());
    assert_eq!(browser.alt_text(&image).await, nothing);
    assert_eq!(browser.alt_text(&other).await, nothing);
    assert_eq!(server.runs(), 1);

    // Another device can still ask, or add images to the draft, also while the AI works on one of them.
    for image in [&image, &other] {
        let mut refused = browser.write_alt_text(image).await;
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        let error = json_body(&mut refused).await["error"].take();
        assert_eq!(error, "This post is on its way, so it cannot change now.");
    }
    let late = [id(), id(), id()];
    for image in &late {
        upload_png(&browser, image).await;
    }
    for asked in &late[..2] {
        browser.write_alt_text(asked).await;
    }
    fs::remove_file(server.program("claude.go")).unwrap();
    let ((), ()) = tokio::join!(server.write_alt_texts(), async {
        until("the AI works again", || server.runs() == 2).await;
        let before = json!({ "id": post, "text": "Look", "media_ids": [image] });
        let after = json!({ "id": post, "text": "Look", "media_ids": [&image, &late[0], &late[1], &late[2]] });
        assert_eq!(
            browser.push(save(&post, &[before], &[after])).await.0,
            Value::Null
        );
        fs::write(server.program("claude.go"), "").unwrap();
    });
    for image in &late {
        assert_eq!(browser.alt_text(image).await, nothing);
    }
    assert_eq!(server.runs(), 2);

    // The user can ask again once the post is a draft again.
    browser.unschedule(&post, &x).await;
    let accepted = browser.write_alt_text(&image).await;
    assert_eq!(accepted.status(), StatusCode::NO_CONTENT);
    server.write_alt_texts().await;
    assert_eq!(browser.alt_text(&image).await.0, "A cat.");
}

#[tokio::test]
async fn a_request_that_fails_does_not_stop_the_ai() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let x = browser.channel("twitter").await;
    let image = id();
    upload_png(&browser, &image).await;
    let (post, _) = browser.draft_with(&image, "", &[&x]).await;
    let delivery = publish_seen(&browser, &post, &image, "", Some(1)).await;
    assert_eq!(delivery["state"], "failed");
    server.write_alt_texts().await;
    assert_eq!(browser.alt_text(&image).await.0, "A cat.");
}

#[tokio::test]
async fn an_image_that_went_out_is_only_described_if_the_user_asks() {
    let fake = Fake::start().await;
    let server = Server::with_services(fake.options());
    let browser = connect(&server, &fake).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let x = browser.channel("twitter").await;
    let image = id();
    upload_png(&browser, &image).await;
    let (post, _) = browser.draft_with(&image, "", &[&x]).await;
    publish_seen(&browser, &post, &image, "", None).await;
    let published = "UPDATE delivery SET state = 'published'";
    let change = move |conn: &Connection| conn.execute(published, ());
    server.app.write(change).await.unwrap();

    // It came back with a backup.
    let again = "UPDATE media SET alt_source = 'pending', alt_due = 1";
    let change = move |conn: &Connection| conn.execute(again, ());
    server.app.write(change).await.unwrap();
    server.write_alt_texts().await;
    assert_eq!(browser.alt_text(&image).await.1, "none");
    assert_eq!(server.runs(), 0);

    // The post can still get a new image for the other channels.
    let new = id();
    upload_png(&browser, &new).await;
    let before = json!({ "id": post, "text": "Look", "media_ids": [image] });
    let after = json!({ "id": post, "text": "Look", "media_ids": [image, new] });
    browser.push(save(&post, &[before], &[after])).await;
    browser.write_alt_text(&image).await;
    server.write_alt_texts().await;
    assert_eq!(browser.alt_text(&new).await.0, "A cat.");
    assert_eq!(browser.alt_text(&image).await.0, "A cat.");
}

#[tokio::test]
async fn an_image_of_a_single_channel_goes_with_its_text() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let (post, image) = (id(), id());
    upload_png(&browser, &image).await;
    let own = json!([{ "id": id(), "text": "For my colleagues", "media_ids": [image] }]);
    let variant = json!({
        "type": "save_variant", "post": post, "channel": id(), "base": null, "segments": own,
    });
    browser
        .push_all(&[save(&post, &[], &[segment(&post, "Hi")]), with_id(variant)])
        .await;
    server.write_alt_texts().await;
    let prompt: Value = serde_json::from_str(&server.left("claude.prompt")).unwrap();
    let text = &prompt["message"]["content"][1]["text"];
    assert_eq!(text, r#"{"post":"For my colleagues"}"#);
}

#[tokio::test]
async fn an_alt_text_that_the_user_asks_for_is_written_at_once() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let (_, image) = browser.post_with_image().await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    tokio::join!(until_described(&browser, &image), async {
        // The server has nothing to do by then.
        tokio::time::sleep(Duration::from_millis(50)).await;
        browser.write_alt_text(&image).await;
    });
}

#[tokio::test]
async fn images_are_described_only_if_the_user_wants_that() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let settings = json!({ "id": id(), "type": "save_ai_settings", "describe_images": false });
    let (error, row) = browser.push(settings).await;
    assert_eq!(error, Value::Null);
    let nil = "00000000-0000-0000-0000-000000000000";
    let data = json!({ "describe_images": false });
    assert_eq!(
        row,
        json!({ "entity": "ai_settings", "id": nil, "seq": 1, "data": data })
    );
    let (_, image) = browser.post_with_image().await;
    assert_eq!(browser.alt_text(&image).await.1, "none");
    // The browser can know that before the server does.
    let on = json!({ "id": id(), "type": "save_ai_settings", "describe_images": true });
    browser.push(on).await;
    let image = id();
    upload_png(&browser, &format!("{image}?describe=false")).await;
    assert_eq!(browser.alt_text(&image).await.1, "none");
    // The button works anyway.
    browser.write_alt_text(&image).await;
    assert_eq!(browser.alt_text(&image).await.1, "pending");
}

#[tokio::test]
async fn turning_descriptions_off_also_stops_those_that_are_waiting() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let (_, asked) = browser.post_with_image().await;
    let (_, automatic) = browser.post_with_image().await;
    browser.write_alt_text(&asked).await;
    let settings = json!({ "id": id(), "type": "save_ai_settings", "describe_images": false });
    browser.push(settings).await;
    server.write_alt_texts().await;
    assert_eq!(browser.alt_text(&asked).await.1, "ai");
    assert_eq!(browser.alt_text(&automatic).await.1, "none");
}

#[tokio::test]
async fn every_image_waits_for_an_alt_text_of_the_user() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says("A cat."));
    let (_, asked) = browser.post_with_image().await;
    let (_, waiting) = browser.post_with_image().await;
    browser.write_alt_text(&asked).await;
    let wait = alt_text::write_pending(&server.app).await.unwrap().unwrap();
    assert!(wait <= Duration::from_secs(4), "{wait:?}");
    assert_eq!(browser.alt_text(&asked).await.1, "ai");
    assert_eq!(browser.alt_text(&waiting).await.1, "pending");
}

#[tokio::test]
async fn alt_texts_use_the_model_of_the_settings_and_edits_that_of_the_browser() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says("Hello"));
    let settings = json!({ "id": id(), "type": "save_ai_settings", "model": "claude/opus" });
    browser.push(settings).await;
    let (_, image) = browser.post_with_image().await;
    server.write_alt_texts().await;
    assert_eq!(browser.alt_text(&image).await.0, "Hello");
    assert!(server.left("claude.args").contains("--model=opus\n"));

    for (model, expected) in [("claude/opus", "--model=opus\n"), ("", "--model=sonnet\n")] {
        assert_eq!(browser.edit("Hi", model).await["text"], "Hello");
        assert!(server.left("claude.args").contains(expected));
    }
}

#[tokio::test]
async fn a_restored_text_of_the_ai_replaces_nothing() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    server.install_claude(SUBSCRIPTION, &says("A dog."));
    let (post, image) = browser.post_with_image().await;
    let restore = |text: &str| {
        json!({
            "id": id(), "type": "save_alt_text", "media": image, "post": post,
            "base": "", "text": text, "by_ai": true,
        })
    };
    browser.push(restore("A cat.")).await;
    let restored = ("A cat.".to_owned(), "ai".to_owned(), Value::Null);
    assert_eq!(browser.alt_text(&image).await, restored);
    server.write_alt_texts().await;
    assert_eq!(server.runs(), 0);

    browser.push(restore("Another cat.")).await;
    assert_eq!(browser.alt_text(&image).await, restored);

    // Nor does it come back after the user cleared it.
    browser.save_alt_text(&image, &post, "A cat.", "").await;
    browser.push(restore("A cat.")).await;
    let cleared = (String::new(), "user".to_owned(), Value::Null);
    assert_eq!(browser.alt_text(&image).await, cleared);
}

#[tokio::test]
async fn buttons_keep_only_what_the_user_changed() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let button = id();
    let change = |mut change: Value| {
        change["id"] = id().into();
        change["type"] = "save_ai_action".into();
        change["action"] = button.clone().into();
        change
    };
    browser
        .push(change(json!({ "label": "Shout", "position": 5 })))
        .await;
    let (error, row) = browser
        .push(change(
            json!({ "removed": true, "prompt": "Louder", "position": 2 }),
        ))
        .await;
    assert_eq!(error, Value::Null);
    let data = json!({ "label": "Shout", "prompt": "Louder", "position": 2, "removed": true });
    assert_eq!(
        row,
        json!({ "entity": "ai_action", "id": button, "seq": 2, "data": data })
    );

    let (error, _) = browser
        .push(change(json!({ "prompt": "a".repeat(5_001) })))
        .await;
    assert!(error.as_str().unwrap().contains("5000 in its instruction"));
    assert_eq!(browser.data(&button).await, data);

    let reset = json!({ "id": id(), "type": "reset_ai_action", "action": button });
    assert_eq!(browser.push(reset).await.0, Value::Null);
    assert_eq!(browser.data(&button).await, Value::Null);
}

#[tokio::test]
async fn a_post_without_an_image_has_nothing_to_describe() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let post = id();
    browser
        .push(save(&post, &[], &[segment(&post, "Hi")]))
        .await;
    let response = browser.write_alt_text(&post).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
}
