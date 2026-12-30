//! Networks that Piggy publishes to by itself, with a login that the user pasted. They publish a post as soon as
//! they get it, so Piggy keeps the time.

pub mod bluesky;
pub mod discord;
pub mod mastodon;
pub mod telegram;

use std::time::Duration;

use serde::{Deserialize, Serialize};
use url::Url;

use super::{Created, Failure, File, Look, RemoteFile, Segment, Services, Submission};
use crate::{
    channel::Stored,
    delivery::{Attempt, Content},
    id::Id,
};
use bluesky::Bluesky;
use discord::Discord;
use mastodon::Mastodon;
use telegram::Telegram;

/// How much earlier than Piggy sent it a post can be, in seconds, because no two clocks are the same.
const EARLY: i64 = 5 * 60;
/// How long after its time a post can come, in seconds: Piggy sends it late if it could not do it before.
const LATE: i64 = 20 * 60;

/// What the user enters to add an account.
#[derive(Deserialize)]
#[serde(tag = "network", rename_all = "lowercase")]
pub enum Form {
    Mastodon(mastodon::Form),
    Bluesky(bluesky::Form),
    Telegram(telegram::Form),
    Discord(discord::Form),
}

/// What it takes to use an account. The database has it as JSON, and nobody else gets to see it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "network", rename_all = "lowercase")]
pub enum Login {
    Mastodon(mastodon::Login),
    Bluesky(bluesky::Login),
    Telegram(telegram::Login),
    Discord(discord::Login),
}

/// What the user entered besides the secret, and whose login it is if that is not the account itself.
#[derive(Serialize)]
#[serde(untagged)]
pub enum Place {
    Server { server: Url },
    Handle { handle: String },
    Chat { bot: String, chat: String },
    Link { link: String },
}

/// A post of a thread that is online.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub id: String,
    pub url: Option<String>,
    pub at: i64,
}

/// What an account is called.
#[derive(Clone)]
pub struct Names {
    pub name: String,
    /// Without "@".
    pub handle: Option<String>,
}

/// A post that could be one that Piggy sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Posted {
    pub part: Part,
    pub text: String,
    /// The post that it answers.
    pub reply_to: Option<String>,
    /// It came at the time when Piggy sent the other one.
    pub same_time: bool,
    /// It was written with the application that the access token belongs to, as far as the network says, and the names of
    /// its files do not say that it is another one.
    pub is_own: bool,
    /// How many files it has.
    pub files: usize,
    /// The content warning.
    pub warning: String,
}

/// What an account has published.
pub struct Posts {
    pub posts: Vec<Posted>,
    /// Whether there cannot be another one.
    pub is_all: bool,
}

/// The login that the form is for, if it works, and the channel of the account. `known` are the channels of all accounts
/// that there are or were, with the logins of those that are there.
pub async fn connect(
    services: &Services,
    form: Form,
    known: &[(Option<Login>, Stored)],
) -> Result<(Login, Stored), Failure> {
    match form {
        Form::Mastodon(form) => {
            let (login, stored) = mastodon::connect(services, form).await?;
            Ok((Login::Mastodon(login), stored))
        }
        Form::Bluesky(form) => {
            let (login, stored) = bluesky::connect(services, form).await?;
            Ok((Login::Bluesky(login), stored))
        }
        Form::Telegram(form) => {
            let (login, stored) = telegram::connect(services, form, known).await?;
            Ok((Login::Telegram(login), stored))
        }
        Form::Discord(form) => {
            let (login, stored) = discord::connect(services, form).await?;
            Ok((Login::Discord(login), stored))
        }
    }
}

/// Fails if the next post of the submission is not there, although the network said that it published it. `gone` says why
/// that can be. `is_missing` has the question twice, because a large server can need a moment. The second one is only asked
/// if it has to be.
async fn make_sure(
    services: &Services,
    submission: &Submission,
    gone: &str,
    is_missing: [impl Future<Output = Result<bool, Failure>>; 2],
) -> Result<(), Failure> {
    let [first, second] = is_missing;
    let first = first.await;
    if let Ok(false) = first {
        return Ok(());
    }
    tokio::time::sleep(services.options.upload_retry).await;
    let failure = match (first, second.await) {
        (_, Ok(false)) => return Ok(()),
        (Ok(_), Ok(true)) => return Err(Failure::refused(gone)),
        (_, Err(failure)) | (Err(failure), _) => failure,
    };
    // If another post follows, it is an answer to this one, and the network refuses it if this one is not there.
    if submission.parts.len() + 1 < submission.segments.len() {
        return Ok(());
    }
    // Whatever went wrong with the question says nothing about the post.
    Err(Failure::unclear(failure.message))
}

impl Login {
    pub fn client(self, services: &Services) -> Direct<'_> {
        match self {
            Self::Mastodon(login) => Direct::Mastodon(Mastodon { services, login }),
            Self::Bluesky(login) => Direct::Bluesky(Bluesky::new(services, login)),
            Self::Telegram(login) => Direct::Telegram(Telegram { services, login }),
            Self::Discord(login) => Direct::Discord(Discord { services, login }),
        }
    }

    /// The name of the network in the catalog.
    pub fn network(&self) -> &'static str {
        match self {
            Self::Mastodon(_) => mastodon::PLATFORM,
            Self::Bluesky(_) => bluesky::PLATFORM,
            Self::Telegram(_) => telegram::PLATFORM,
            Self::Discord(_) => discord::PLATFORM,
        }
    }

    /// `organization` is that of the channel.
    pub fn place(&self, organization: Option<String>) -> Place {
        match self {
            Self::Mastodon(login) => Place::Server {
                server: login.server.clone(),
            },
            Self::Bluesky(login) => Place::Handle {
                handle: login.handle.clone(),
            },
            Self::Telegram(login) => Place::Chat {
                bot: login.bot.clone(),
                chat: organization.unwrap_or_else(|| login.chat.to_string()),
            },
            Self::Discord(login) => Place::Link { link: login.link() },
        }
    }
}

/// An account with its login.
pub enum Direct<'a> {
    Mastodon(Mastodon<'a>),
    Bluesky(Bluesky<'a>),
    Telegram(Telegram<'a>),
    Discord(Discord<'a>),
}

impl Direct<'_> {
    /// The account as a channel, which is `known` already. Shows whether the login works.
    pub async fn channel(&self, known: &Stored) -> Result<Stored, Failure> {
        match self {
            Self::Mastodon(mastodon) => mastodon.channel().await,
            Self::Bluesky(bluesky) => bluesky.channel().await,
            Self::Telegram(telegram) => telegram.channel(known).await,
            Self::Discord(discord) => discord.channel().await,
        }
    }

    pub async fn upload(&self, file: &File) -> Result<RemoteFile, Failure> {
        match self {
            Self::Mastodon(mastodon) => mastodon.upload(file).await,
            Self::Bluesky(bluesky) => bluesky.upload(file).await,
            // They get the file together with the post.
            Self::Telegram(_) | Self::Discord(_) => Ok(RemoteFile {
                id: file.name.clone(),
                ..RemoteFile::default()
            }),
        }
    }

    /// Publishes the first post of the submission that is not out yet, or all of them if the network does that at once.
    pub async fn create(
        &self,
        submission: &Submission,
        may_go: impl Future<Output = Result<(), Failure>>,
    ) -> Result<Created, Failure> {
        match self {
            Self::Mastodon(mastodon) => {
                may_go.await?;
                let part = mastodon.create(submission).await?;
                Ok(Created::Out(vec![part], None))
            }
            Self::Bluesky(bluesky) => {
                let parts = bluesky.create(submission, may_go).await?;
                Ok(Created::Out(parts, None))
            }
            Self::Telegram(telegram) => telegram.create(submission, may_go).await,
            Self::Discord(discord) => discord.create(submission, may_go).await,
        }
    }

    /// See [`Client::check`](super::Client::check).
    pub async fn check(
        &self,
        channel: &Stored,
        segments: &[Segment],
    ) -> Result<Option<String>, Failure> {
        match self {
            Self::Mastodon(_) => Ok(None),
            Self::Bluesky(bluesky) => bluesky.prepare(segments).await.map(|()| None),
            Self::Telegram(telegram) => telegram.check(channel, segments).await,
            Self::Discord(discord) => discord.check(segments).await.map(|()| None),
        }
    }

    /// How long a thread waits between two posts.
    pub fn pause(&self) -> Duration {
        match self {
            Self::Mastodon(_) | Self::Bluesky(_) => Duration::ZERO,
            Self::Telegram(telegram) => telegram.services.options.message_pause,
            Self::Discord(discord) => discord.services.options.message_pause,
        }
    }

    /// What the network shows of an attempt, if it does. See [`super::Client::look`].
    pub async fn look(
        &self,
        post: Id,
        attempt: &Attempt,
        rival: Option<&Content>,
    ) -> Result<Look, Failure> {
        match self {
            Self::Mastodon(mastodon) => mastodon.posts(attempt).await.map(Look::Out),
            Self::Bluesky(bluesky) => bluesky.look(post, &attempt.content, rival).await,
            Self::Telegram(_) => Ok(Look::Never),
            Self::Discord(discord) => discord.posts(attempt).await.map(Look::Out),
        }
    }
}
