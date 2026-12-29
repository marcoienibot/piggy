//! Claude, through the `claude` program.

use std::{ffi::OsString, io, path::Path, sync::Arc};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;

use super::{
    Failure, Model,
    cli::{Process, Workspace},
    prompt::{Image, Prompt, SCHEMA, has},
};

/// The one that Piggy uses if the user did not choose: good at this, and fast.
pub const PREFERRED: &str = "sonnet";
/// The tool with which the program returns an answer in the shape of [`SCHEMA`]. It does nothing else.
const ANSWER_TOOL: &str = "StructuredOutput";
/// In bytes. A multiple of 3, so that the parts can be encoded one by one.
const IMAGE_PART: u64 = 48 * 1024;

pub async fn models(workspace: &Arc<Workspace>, program: &Path) -> Result<Vec<Model>, Failure> {
    let session = open(workspace, program, &[]).await?;
    session.process.finish().await;
    Ok(session.models)
}

pub async fn answer(
    workspace: &Arc<Workspace>,
    program: &Path,
    model: &str,
    prompt: &Prompt,
) -> Result<String, Failure> {
    let args = [
        format!("--model={model}"),
        "--effort=low".into(),
        format!("--system-prompt={}", prompt.system),
        format!("--json-schema={SCHEMA}"),
    ];
    let Session {
        mut process,
        models,
        email,
    } = open(workspace, program, &args).await?;
    if !models.iter().any(|known| known.id == model) {
        return Err(Failure::UnknownModel);
    }

    process
        .write(br#"{"type":"user","message":{"role":"user","content":["#)
        .await;
    if let Some(image) = &prompt.image {
        write_image(&mut process, image).await?;
    }
    let text = json!({ "type": "text", "text": prompt.message });
    process.write(format!("{text}]}}}}\n").as_bytes()).await;
    process.close_input();

    let mut is_isolated = false;
    let mut is_limited = false;
    while let Some(event) = next_event(&mut process).await? {
        match event["type"].as_str() {
            Some("system") if event["subtype"] == "init" => {
                check_isolation(&event)?;
                is_isolated = true;
            }
            Some("rate_limit_event") => {
                is_limited = event["rate_limit_info"]["status"] == "rejected";
            }
            Some("result") => {
                let text = result(&event, is_limited)?;
                if !is_isolated {
                    return Err(Failure::NotIsolated);
                }
                // As the user would get it.
                let answer = prompt.clean(&text);
                if email.is_some_and(|email| has(&answer, &email) && !prompt.has(&email)) {
                    return Err(Failure::NamesOwner);
                }
                return Ok(text);
            }
            _ => {}
        }
    }
    Err(Failure::Unexpected(process.finish().await.1))
}

struct Session {
    process: Process,
    models: Vec<Model>,
    /// Of the owner's account. The program tells it the model, and has no option against that. A post must
    /// not get it out.
    email: Option<String>,
}

/// Starts the program and shakes hands with it as the official SDK does. That shows who pays, before the
/// program gets anything to send.
async fn open(
    workspace: &Arc<Workspace>,
    program: &Path,
    args: &[String],
) -> Result<Session, Failure> {
    let isolation = [
        "-p",
        "--input-format=stream-json",
        "--output-format=stream-json",
        "--verbose",
        "--tools=",
        "--strict-mcp-config",
        "--setting-sources=",
        "--disable-slash-commands",
        "--no-session-persistence",
    ];
    let args: Vec<OsString> = isolation
        .into_iter()
        .map(Into::into)
        .chain(args.iter().map(Into::into))
        .collect();
    let environment = [
        // Otherwise `@path` in a post would add that file to the prompt, although there are no tools.
        ("CLAUDE_CODE_DISABLE_ATTACHMENTS", "1"),
        // The model does not need to know the system and the directory.
        ("CLAUDE_CODE_DISABLE_ENVIRONMENT_INFO", "1"),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
    ];
    let mut process = Process::start(workspace, program, &args, &environment).await?;
    let hello = json!({
        "type": "control_request", "request_id": "1", "request": { "subtype": "initialize" },
    });
    process.write(format!("{hello}\n").as_bytes()).await;
    while let Some(event) = next_event(&mut process).await? {
        if event["type"] == "control_response" {
            let answer = &event["response"]["response"];
            check_subscription(&answer["account"])?;
            return Ok(Session {
                process,
                models: usable_models(&answer["models"]),
                email: answer["account"]["email"].as_str().map(str::to_owned),
            });
        }
    }
    Err(Failure::Unexpected(process.finish().await.1))
}

async fn next_event(process: &mut Process) -> Result<Option<Value>, Failure> {
    let Some(line) = process.next_line().await? else {
        return Ok(None);
    };
    // Whatever is not an event is a message for people.
    Ok(Some(serde_json::from_str(&line).unwrap_or_default()))
}

fn check_subscription(account: &Value) -> Result<(), Failure> {
    if !account["apiKeySource"].is_null() || account["apiProvider"] != "firstParty" {
        return Err(Failure::NotSubscription);
    }
    if account["subscriptionType"].is_null() {
        return Err(Failure::SignedOut);
    }
    Ok(())
}

/// The program lists what it can do before it sends anything on.
fn check_isolation(init: &Value) -> Result<(), Failure> {
    let is_empty = |list: &Value| list.as_array().is_some_and(Vec::is_empty);
    let has_tools = init["tools"]
        .as_array()
        .is_none_or(|tools| tools.iter().any(|tool| tool != ANSWER_TOOL));
    if has_tools || !is_empty(&init["mcp_servers"]) {
        return Err(Failure::NotIsolated);
    }
    if init["apiKeySource"] != "none" {
        return Err(Failure::NotSubscription);
    }
    Ok(())
}

fn usable_models(models: &Value) -> Vec<Model> {
    let models = models.as_array().map(Vec::as_slice).unwrap_or_default();
    let usable = models.iter().filter(|model| {
        // Older ones. `default` is the program's default, and Piggy has its own.
        let is_extra = model["overflow"] == true || model["value"] == "default";
        // Fable can cost usage credits on top of the plan, and the program does not ask in this mode.
        let can_cost_extra = model["resolvedModel"]
            .as_str()
            .is_none_or(|name| name.contains("fable") || name.contains("[1m]"));
        !is_extra && !can_cost_extra
    });
    usable
        .filter_map(|model| {
            Some(Model {
                id: model["value"].as_str()?.to_owned(),
                name: model["displayName"].as_str()?.to_owned(),
            })
        })
        .collect()
}

/// Sends the file as it is, in small parts. The program scales it down.
async fn write_image(process: &mut Process, image: &Image) -> io::Result<()> {
    let mut file = tokio::fs::File::open(&image.path).await?;
    let start = format!(
        r#"{{"type":"image","source":{{"type":"base64","media_type":"{}","data":""#,
        image.mime
    );
    process.write(start.as_bytes()).await;
    let mut part = Vec::new();
    loop {
        part.clear();
        (&mut file).take(IMAGE_PART).read_to_end(&mut part).await?;
        if part.is_empty() {
            break;
        }
        process.write(STANDARD.encode(&part).as_bytes()).await;
    }
    process.write(br#""}},"#).await;
    Ok(())
}

fn result(event: &Value, is_limited: bool) -> Result<String, Failure> {
    if let Some(text) = event["structured_output"]["text"].as_str() {
        return Ok(text.to_owned());
    }
    let problem = event["result"].as_str().unwrap_or_default().to_owned();
    match event["api_error_status"].as_u64() {
        _ if is_limited => Err(Failure::UsageLimit),
        Some(429) => Err(Failure::UsageLimit),
        Some(401) => Err(Failure::SignedOut),
        _ => Err(Failure::Unexpected(problem)),
    }
}
