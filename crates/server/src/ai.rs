//! AI help with writing. It runs the official programs of the providers with the owner's sign-in, and with
//! nothing else: no tools and no configuration, because the post can come from anyone.

mod claude;
mod cli;
mod codex;
mod prompt;

pub mod alt_text;
pub mod settings;

use std::{convert::Infallible, path::PathBuf, sync::Arc, time::Duration};

use axum::{
    Extension, Json,
    extract::{State, rejection::JsonRejection},
    http::{HeaderName, StatusCode},
    response::{
        IntoResponse, Sse,
        sse::{Event, KeepAlive},
    },
};
use clap::Args;
use futures_util::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tracing::warn;

use self::{cli::Workspace, prompt::Prompt};
use crate::{
    auth::Session,
    http::{ApiError, App},
};

/// In characters. More than what any network takes as a post.
const MAX_POST: usize = 20_000;
/// In characters. The web app does not take more either.
const MAX_ANSWER: usize = 100_000;
/// How long the AI may take for one answer.
const MAX_RUN: Duration = Duration::from_secs(120);
/// How long a program may take to say whether it is ready.
const MAX_CHECK: Duration = Duration::from_secs(20);
/// Tells the browser that the run goes on, and the server whether the browser is still there.
const KEEP_ALIVE: Duration = Duration::from_secs(10);

/// To add one, write a module like `claude` and follow the compiler.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Provider {
    Claude,
    Codex,
}

impl Provider {
    /// If the user did not choose a model, the first one that is ready is used.
    const ALL: [Self; 2] = [Self::Claude, Self::Codex];

    /// The name of its program, and the first part of the names of its models, as in `claude/sonnet`.
    fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
        }
    }

    fn sign_in(self) -> &'static str {
        match self {
            Self::Claude => "claude auth login",
            Self::Codex => "codex login",
        }
    }

    /// The model to use if the user did not choose one.
    fn preferred(self, models: &[Model]) -> Option<&Model> {
        let preferred = match self {
            Self::Claude => models.iter().find(|model| model.id == claude::PREFERRED),
            Self::Codex => None,
        };
        preferred.or(models.first())
    }
}

#[derive(Args, Clone, Debug)]
pub struct Options {
    /// Path of the `claude` program [default: searched in PATH and the usual places]
    #[arg(long, env = "PIGGY_CLAUDE_PATH", value_name = "PATH")]
    pub claude_path: Option<PathBuf>,

    /// Path of the `codex` program [default: searched in PATH and the usual places]
    #[arg(long, env = "PIGGY_CODEX_PATH", value_name = "PATH")]
    pub codex_path: Option<PathBuf>,

    #[arg(skip = MAX_RUN)]
    pub max_run: Duration,
}

pub struct Ai {
    options: Options,
    /// Only one program runs at a time, because they need much more memory than Piggy. The others wait
    /// here, in order.
    turn: Arc<Semaphore>,
    /// Wakes [`alt_text::work`].
    wake: Notify,
}

#[derive(Debug, PartialEq, Serialize)]
struct Model {
    id: String,
    name: String,
}

/// Why there is no answer.
#[derive(Debug)]
enum Failure {
    NotInstalled,
    SignedOut,
    NotSubscription,
    NotIsolated,
    UnknownModel,
    UsageLimit,
    TimedOut,
    /// The answer has the email address of the owner, which the author did not write.
    NamesOwner,
    /// What the program said about it, or nothing.
    Unexpected(String),
}

impl Failure {
    /// Whether the next run would fail for the same reason.
    fn is_lasting(&self) -> bool {
        !matches!(
            self,
            Self::TimedOut | Self::NamesOwner | Self::Unexpected(_)
        )
    }

    /// For the user.
    fn explain(&self, provider: Provider) -> String {
        let (name, program, sign_in) = (provider.name(), provider.id(), provider.sign_in());
        match self {
            Self::NotInstalled => {
                format!(
                    "The program “{program}” is not on the server, or Piggy does not find it. Install it, and run “{sign_in}” as the user that runs Piggy."
                )
            }
            Self::SignedOut => format!(
                "{name} is signed out. Run “{sign_in}” on the server, as the user that runs Piggy."
            ),
            Self::NotSubscription => format!(
                "{name} is signed in with an API key or a cloud account, where every use costs money. Piggy only uses a subscription. Run “{sign_in}” on the server to sign in with yours."
            ),
            Self::NotIsolated => format!(
                "Piggy stopped {name}, because this version of “{program}” gives the AI access to the server. Update Piggy, or use another model."
            ),
            Self::UnknownModel => {
                format!("{name} does not have the chosen model any more. Choose another one.")
            }
            Self::UsageLimit => {
                format!("The usage limit of your {name} plan is reached. Try again later.")
            }
            Self::TimedOut => format!("{name} took too long to answer."),
            Self::NamesOwner => format!(
                "{name} put the email address of your account into the text, so Piggy did not use the answer."
            ),
            Self::Unexpected(message) if message.is_empty() => {
                format!("{name} gave no answer that Piggy understands.")
            }
            Self::Unexpected(message) => {
                let message: String = message.chars().take(300).collect();
                format!("{name} did not work: {message}")
            }
        }
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::Unexpected(error.to_string())
    }
}

/// A failure, explained to the user.
struct Problem {
    text: String,
    is_lasting: bool,
}

impl Problem {
    fn new(provider: Provider, failure: &Failure) -> Self {
        Self {
            // Not for the log, because it can have what the program said about a draft.
            text: failure.explain(provider),
            is_lasting: failure.is_lasting(),
        }
    }

    fn lasting(text: &str) -> Self {
        Self {
            text: text.into(),
            is_lasting: true,
        }
    }
}

impl From<anyhow::Error> for Problem {
    fn from(error: anyhow::Error) -> Self {
        warn!("an AI run failed: {error:#}");
        Self {
            text: "Something went wrong. The server log has the details.".into(),
            is_lasting: false,
        }
    }
}

impl Ai {
    pub fn new(options: Options) -> Self {
        Self {
            options,
            turn: Arc::new(Semaphore::new(1)),
            wake: Notify::new(),
        }
    }

    fn program(&self, provider: Provider) -> Result<PathBuf, Failure> {
        let configured = match provider {
            Provider::Claude => &self.options.claude_path,
            Provider::Codex => &self.options.codex_path,
        };
        cli::find(provider.id(), configured.as_deref()).ok_or(Failure::NotInstalled)
    }

    fn is_installed(&self) -> bool {
        let mut providers = Provider::ALL.into_iter();
        providers.any(|provider| self.program(provider).is_ok())
    }

    /// The models that can be used now. Asking costs nothing.
    async fn models(
        &self,
        workspace: &Arc<Workspace>,
        provider: Provider,
    ) -> Result<Vec<Model>, Failure> {
        let program = self.program(provider)?;
        let models = async {
            match provider {
                Provider::Claude => claude::models(workspace, &program).await,
                Provider::Codex => codex::models(workspace, &program).await,
            }
        };
        within(self.options.max_run.min(MAX_CHECK), models).await
    }

    /// Waits until nothing else runs.
    async fn turn(&self) -> OwnedSemaphorePermit {
        let turn = self.turn.clone().acquire_owned().await;
        turn.expect("the semaphore is never closed")
    }

    /// Waits until the last program has ended. Call this after everything that wanted an answer is gone.
    pub async fn stop(&self) {
        let _ = tokio::time::timeout(cli::GRACE * 2, self.turn()).await;
    }

    /// The best model of the first provider that is ready.
    async fn choose(&self, workspace: &Arc<Workspace>) -> Result<(Provider, String), Problem> {
        let mut problem = None;
        for provider in Provider::ALL {
            match self.models(workspace, provider).await {
                Ok(models) => {
                    if let Some(model) = provider.preferred(&models) {
                        return Ok((provider, model.id.clone()));
                    }
                }
                Err(Failure::NotInstalled) => {}
                Err(failure) => {
                    let new = Problem::new(provider, &failure);
                    // One that may be over soon counts more: the next run can work.
                    let is_better = |old: &Problem| old.is_lasting && !new.is_lasting;
                    if problem.as_ref().is_none_or(is_better) {
                        problem = Some(new);
                    }
                }
            }
        }
        Err(problem.unwrap_or_else(|| Problem::lasting("No AI is set up on the server.")))
    }
}

async fn within<T>(
    limit: Duration,
    run: impl Future<Output = Result<T, Failure>>,
) -> Result<T, Failure> {
    let result = tokio::time::timeout(limit, run).await;
    result.unwrap_or(Err(Failure::TimedOut))
}

/// Asks a model, or the one that fits best if `model` is empty. The answer has no space around it.
/// Dropping the future stops the program.
async fn ask(
    app: &App,
    turn: OwnedSemaphorePermit,
    model: &str,
    prompt: &Prompt,
) -> Result<String, Problem> {
    let workspace = Workspace::new(turn).map_err(anyhow::Error::from)?;
    let (provider, model) = if model.is_empty() {
        app.ai.choose(&workspace).await?
    } else {
        let mut providers = Provider::ALL.into_iter();
        model
            .split_once('/')
            .and_then(|(id, model)| Some((providers.find(|p| p.id() == id)?, model.to_owned())))
            .ok_or_else(|| Problem::lasting("Piggy does not know the chosen model."))?
    };

    let answer = async {
        let program = app.ai.program(provider)?;
        let answer = match provider {
            Provider::Claude => claude::answer(&workspace, &program, &model, prompt).await,
            Provider::Codex => codex::answer(&workspace, &program, &model, prompt).await,
        }?;
        let answer = prompt.clean(&answer);
        if answer.is_empty() || answer.chars().count() > MAX_ANSWER {
            return Err(Failure::Unexpected(String::new()));
        }
        Ok(answer)
    };
    let answer = within(app.ai.options.max_run, answer).await;
    answer.map_err(|failure| Problem::new(provider, &failure))
}

#[derive(Serialize)]
pub struct Status {
    providers: Vec<ProviderStatus>,
    /// The model that is used if the user did not choose one.
    automatic: Option<String>,
}

#[derive(Serialize)]
struct ProviderStatus {
    name: &'static str,
    is_installed: bool,
    /// Why it cannot be used, and what to do about it.
    problem: Option<String>,
    /// Their ids are like `claude/sonnet` here.
    models: Vec<Model>,
}

/// `GET /api/ai`: what can be used. Asks the programs every time, because the owner signs in and out
/// without Piggy.
pub async fn status(State(app): State<Arc<App>>) -> Result<Json<Status>, ApiError> {
    tokio::select! {
        status = check(&app.ai) => Ok(Json(status?)),
        () = app.stopping() => {
            Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Piggy is stopping."))
        }
    }
}

async fn check(ai: &Ai) -> anyhow::Result<Status> {
    let workspace = Workspace::new(ai.turn().await)?;
    let mut status = Status {
        providers: Vec::new(),
        automatic: None,
    };
    for provider in Provider::ALL {
        let result = ai.models(&workspace, provider).await;
        let problem = result
            .as_ref()
            .err()
            .map(|failure| failure.explain(provider));
        let is_installed = !matches!(result, Err(Failure::NotInstalled));
        let mut models = result.unwrap_or_default();
        let public_id = |model: &Model| format!("{}/{}", provider.id(), model.id);
        status.automatic = status
            .automatic
            .or_else(|| provider.preferred(&models).map(public_id));
        for model in &mut models {
            model.id = public_id(model);
        }
        status.providers.push(ProviderStatus {
            name: provider.name(),
            is_installed,
            problem,
            models,
        });
    }
    Ok(status)
}

#[derive(Deserialize)]
pub struct Edit {
    instruction: String,
    post: String,
    /// The most characters that the answer should have.
    max_characters: Option<u32>,
    /// Like `claude/sonnet`, or empty for the one that fits best. The browser chooses, because the server
    /// may not have its latest settings yet.
    #[serde(default)]
    model: String,
}

/// What the browser gets to know about its run.
#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum Progress {
    Queued,
    Running,
    Done { text: String },
    Failed { problem: String },
}

/// `POST /api/ai/edit`: sends the progress of the run as events. Closing the connection cancels it.
pub async fn edit(
    State(app): State<Arc<App>>,
    Extension(session): Extension<Session>,
    body: Result<Json<Edit>, JsonRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let Json(edit) = body?;
    if edit.post.chars().count() > MAX_POST {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("This text is too long for the AI. The limit is {MAX_POST} characters."),
        ));
    }
    if edit.post.trim().is_empty() || edit.instruction.chars().count() > settings::MAX_PROMPT {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "The AI needs a text, and an instruction that is not too long.",
        ));
    }
    let run = Run {
        app,
        edit,
        step: Step::Start,
    };
    let events = stream::unfold(run, |mut run| async {
        let app = run.app.clone();
        let progress = tokio::select! {
            progress = run.next() => progress?,
            () = app.stopping() => return None,
        };
        let event = Event::default().json_data(progress);
        Some((Ok::<_, Infallible>(event.expect("progress is JSON")), run))
    });
    // A run never asks the database, which refuses everything else once a session has ended.
    let events = events.take_until(session.ended());
    // Without this, nginx holds the events back.
    let headers = [(HeaderName::from_static("x-accel-buffering"), "no")];
    let keep_alive = KeepAlive::new().interval(KEEP_ALIVE);
    Ok((headers, Sse::new(events).keep_alive(keep_alive)))
}

struct Run {
    app: Arc<App>,
    edit: Edit,
    step: Step,
}

enum Step {
    Start,
    Wait,
    Ask(OwnedSemaphorePermit),
    End,
}

impl Run {
    async fn next(&mut self) -> Option<Progress> {
        let ai = &self.app.ai;
        let (progress, step) = match std::mem::replace(&mut self.step, Step::End) {
            Step::Start => match ai.turn.clone().try_acquire_owned() {
                Ok(turn) => (Progress::Running, Step::Ask(turn)),
                Err(_) => (Progress::Queued, Step::Wait),
            },
            Step::Wait => (Progress::Running, Step::Ask(ai.turn().await)),
            Step::Ask(turn) => {
                let Edit {
                    instruction,
                    post,
                    max_characters,
                    model,
                } = &self.edit;
                let prompt = Prompt::edit(instruction, post, *max_characters);
                let progress = match ask(&self.app, turn, model, &prompt).await {
                    Ok(answer) => Progress::Done {
                        text: with_edges_of(post, &answer),
                    },
                    Err(problem) => Progress::Failed {
                        problem: problem.text,
                    },
                };
                (progress, Step::End)
            }
            Step::End => return None,
        };
        self.step = step;
        Some(progress)
    }
}

/// Models drop the spaces and line breaks around a text, which nobody asked them to.
fn with_edges_of(post: &str, answer: &str) -> String {
    let start = &post[..post.len() - post.trim_start().len()];
    let end = &post[post.trim_end().len()..];
    format!("{start}{answer}{end}")
}
