//! ChatGPT, through the `codex` program.

use std::{ffi::OsString, io, path::Path, sync::Arc};

use anyhow::Context;
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};

use super::{
    Failure, Model,
    cli::{Process, Workspace},
    prompt::{Prompt, SCHEMA},
};

/// What the program adds to a prompt or offers to a model by itself, apart from its features.
const NOTHING_EXTRA: &[&str] = &[
    r#"model_provider="openai""#,
    r#"approval_policy="never""#,
    "include_environment_context=false",
    "include_permissions_instructions=false",
    "project_doc_max_bytes=0",
    "skills.include_instructions=false",
    "tools.experimental_request_user_input.enabled=false",
];

/// Where the program can keep a sign-in. Without the owner's configuration it only looks into the file.
const STORES: [&str; 2] = [
    r#"--config=cli_auth_credentials_store="file""#,
    r#"--config=cli_auth_credentials_store="keyring""#,
];

pub async fn models(workspace: &Arc<Workspace>, program: &Path) -> Result<Vec<Model>, Failure> {
    find_subscription(workspace, program).await?;
    let catalog = catalog(workspace, program).await?;
    let listed = listed(&catalog)?.into_iter().map(|(entry, _)| Model {
        id: entry.slug,
        name: entry.display_name,
    });
    Ok(listed.collect())
}

pub async fn answer(
    workspace: &Arc<Workspace>,
    program: &Path,
    model: &str,
    prompt: &Prompt,
) -> Result<String, Failure> {
    let catalog = catalog(workspace, program).await?;
    let mut listed = listed(&catalog)?.into_iter();
    let (_, entry) = listed
        .find(|(entry, _)| entry.slug == model)
        .ok_or(Failure::UnknownModel)?;
    let mut args = args(workspace, program, model, entry, prompt).await?;
    // Right before the run, because the program has no option that refuses an API key. The one that comes
    // closest, `forced_login_method`, signs the owner out. The run gets the store that was checked.
    args.push(find_subscription(workspace, program).await?.into());
    // Read the prompt from stdin.
    args.push("-".into());

    let mut process = Process::start(workspace, program, &args, &[]).await?;
    process.write(prompt.message.as_bytes()).await;
    process.close_input();
    let mut answer = None;
    let mut problem = String::new();
    while let Some(line) = process.next_line().await? {
        let event: Value = serde_json::from_str(&line).unwrap_or_default();
        match event["type"].as_str() {
            Some("item.started" | "item.updated" | "item.completed") => {
                let item = &event["item"];
                match item["type"].as_str() {
                    Some("agent_message") => answer = item["text"].as_str().map(str::to_owned),
                    Some("reasoning" | "error") => {}
                    // The model used a tool. This version must have one that Piggy cannot turn off.
                    _ => return Err(Failure::NotIsolated),
                }
            }
            Some("turn.completed") => break,
            Some("turn.failed") => problem = message(&event["error"]),
            Some("error") => problem = message(&event),
            _ => {}
        }
    }
    let (success, errors) = process.finish().await;
    let answer = answer.and_then(|json| serde_json::from_str::<Value>(&json).ok());
    match answer.as_ref().and_then(|answer| answer["text"].as_str()) {
        Some(text) if success => Ok(text.to_owned()),
        _ if problem.is_empty() => Err(Failure::Unexpected(errors)),
        _ => Err(failure(problem)),
    }
}

async fn args(
    workspace: &Arc<Workspace>,
    program: &Path,
    model: &str,
    entry: &RawValue,
    prompt: &Prompt,
) -> Result<Vec<OsString>, Failure> {
    let entry = serde_json::from_str(entry.get()).map_err(io::Error::from)?;
    let catalog = json!({ "models": [without_tools(entry, prompt.system)] });
    let catalog = workspace.write("models.json", catalog.to_string())?;
    let schema = workspace.write("schema.json", SCHEMA)?;

    let options = [
        "exec",
        "--json",
        "--ephemeral",
        "--ignore-user-config",
        "--ignore-rules",
        "--skip-git-repo-check",
        "--sandbox=read-only",
        "--web-search=disabled",
        "--effort=low",
    ];
    let mut args: Vec<OsString> = options.into_iter().map(Into::into).collect();
    args.push(format!("--model={model}").into());
    args.push(format!("--output-schema={}", schema.display()).into());
    args.push(
        format!(
            "--config=model_catalog_json={:?}",
            catalog.display().to_string()
        )
        .into(),
    );
    args.extend(
        NOTHING_EXTRA
            .iter()
            .map(|value| format!("--config={value}").into()),
    );
    let features = features(workspace, program).await?;
    args.extend(
        features
            .iter()
            .map(|name| format!("--disable={name}").into()),
    );
    if let Some(image) = &prompt.image {
        args.push(format!("--image={}", image.path.display()).into());
    }
    Ok(args)
}

/// The program offers a model the tools that its entry in the catalog asks for.
fn without_tools(mut entry: Value, instructions: &str) -> Value {
    for (key, value) in [
        ("apply_patch_tool_type", Value::Null),
        ("base_instructions", instructions.into()),
        ("experimental_supported_tools", json!([])),
        ("model_messages", Value::Null),
        ("multi_agent_version", Value::Null),
        ("node_repl_disabled", true.into()),
        ("shell_type", "disabled".into()),
        ("supports_search_tool", false.into()),
        ("tool_mode", Value::Null),
    ] {
        entry[key] = value;
    }
    entry
}

/// All features that can be turned off. Most of them are tools, and new versions bring new ones.
async fn features(workspace: &Arc<Workspace>, program: &Path) -> Result<Vec<String>, Failure> {
    let output = Process::output(workspace, program, &["features", "list"]).await?;
    let features: Vec<String> = output
        .stdout
        .lines()
        .filter(|line| !line.contains(" removed "))
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_owned)
        .collect();
    if !output.success || features.is_empty() {
        return Err(Failure::Unexpected(output.errors));
    }
    Ok(features)
}

/// What the program knows about its models: almost a megabyte of JSON, mostly prompts.
async fn catalog(workspace: &Arc<Workspace>, program: &Path) -> Result<String, Failure> {
    let output = Process::output(workspace, program, &["debug", "models"]).await?;
    if output.success {
        Ok(output.stdout)
    } else {
        Err(Failure::Unexpected(output.errors))
    }
}

#[derive(Deserialize)]
struct Entry {
    slug: String,
    display_name: String,
    visibility: String,
}

/// The models that the program offers to users, with their whole entries.
fn listed(catalog: &str) -> Result<Vec<(Entry, &RawValue)>, Failure> {
    #[derive(Deserialize)]
    struct Catalog<'a> {
        #[serde(borrow)]
        models: Vec<&'a RawValue>,
    }
    let catalog: Catalog = serde_json::from_str(catalog)
        .context("`codex debug models` printed something else")
        .map_err(|error| Failure::Unexpected(format!("{error:#}")))?;
    let entries = catalog.models.into_iter().filter_map(|raw| {
        let entry: Entry = serde_json::from_str(raw.get()).ok()?;
        (entry.visibility == "list").then_some((entry, raw))
    });
    Ok(entries.collect())
}

/// Returns the one of [`STORES`] that has the owner's sign-in, if it is a subscription.
async fn find_subscription(
    workspace: &Arc<Workspace>,
    program: &Path,
) -> Result<&'static str, Failure> {
    for store in STORES {
        let output = Process::output(workspace, program, &["login", "status", store]).await?;
        let status = output.stdout + &output.errors;
        let says = |text| status.lines().any(|line| line.trim() == text);
        if output.success {
            return if says("Logged in using ChatGPT") {
                Ok(store)
            } else {
                Err(Failure::NotSubscription)
            };
        }
        // A server often has no keyring, which is an error too.
        if store == STORES[0] && !says("Not logged in") {
            return Err(Failure::Unexpected(status));
        }
    }
    Err(Failure::SignedOut)
}

fn message(error: &Value) -> String {
    error["message"].as_str().unwrap_or_default().to_owned()
}

fn failure(problem: String) -> Failure {
    let text = problem.to_lowercase();
    if text.contains("usage limit") {
        Failure::UsageLimit
    } else if text.contains("sign in again") {
        Failure::SignedOut
    } else {
        Failure::Unexpected(problem)
    }
}
