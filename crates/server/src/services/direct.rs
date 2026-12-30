//! Networks that Piggy publishes to by itself, with a login that the user pasted. They publish a post as soon as
//! they get it, so Piggy keeps the time.

pub mod mastodon;

use serde::{Deserialize, Serialize};
use url::Url;

use super::{Failure, File, Look, RemoteFile, Services, Submission};
use crate::{channel::Stored, delivery::Attempt};
use mastodon::Mastodon;

/// What the user enters to add an account.
#[derive(Deserialize)]
#[serde(tag = "network", rename_all = "lowercase")]
pub enum Form {
    Mastodon(mastodon::Form),
}

/// What it takes to use an account. The database has it as JSON, and nobody else gets to see it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "network", rename_all = "lowercase")]
pub enum Login {
    Mastodon(mastodon::Login),
}

/// A post of a thread that is online.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub id: String,
    pub url: Option<String>,
    pub at: i64,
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
    /// It was written with the application that the access token belongs to, as far as the network says.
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

/// The login that the form is for, if it works, and the channel of the account.
pub async fn connect(services: &Services, form: Form) -> Result<(Login, Stored), Failure> {
    match form {
        Form::Mastodon(form) => {
            let (login, stored) = mastodon::connect(services, form).await?;
            Ok((Login::Mastodon(login), stored))
        }
    }
}

/// The names of the networks that do not show Piggy what it has published there.
const WITHOUT_LOOK: &[&str] = &[];

pub fn can_look(network: &str) -> bool {
    !WITHOUT_LOOK.contains(&network)
}

impl Login {
    pub fn client(self, services: &Services) -> Direct<'_> {
        match self {
            Self::Mastodon(login) => Direct::Mastodon(Mastodon { services, login }),
        }
    }

    /// The name of the network in the catalog.
    pub fn network(&self) -> &'static str {
        match self {
            Self::Mastodon(_) => mastodon::PLATFORM,
        }
    }

    pub fn server(&self) -> &Url {
        match self {
            Self::Mastodon(login) => &login.server,
        }
    }
}

/// An account with its login.
pub enum Direct<'a> {
    Mastodon(Mastodon<'a>),
}

impl Direct<'_> {
    /// The account as a channel. Shows whether the login works.
    pub async fn channel(&self) -> Result<Stored, Failure> {
        match self {
            Self::Mastodon(mastodon) => mastodon.channel().await,
        }
    }

    pub async fn upload(&self, file: &File) -> Result<RemoteFile, Failure> {
        match self {
            Self::Mastodon(mastodon) => mastodon.upload(file).await,
        }
    }

    /// Publishes the first post of the submission that is not out yet.
    pub async fn create(&self, submission: &Submission) -> Result<Part, Failure> {
        match self {
            Self::Mastodon(mastodon) => mastodon.create(submission).await,
        }
    }

    /// The posts of the account since shortly before an attempt, if the network shows them.
    pub async fn look(&self, attempt: &Attempt) -> Result<Look, Failure> {
        match self {
            Self::Mastodon(mastodon) => mastodon.posts(attempt).await.map(Look::Out),
        }
    }
}
