//! Networks that Piggy publishes to by itself, with a login that the user pasted. They publish a post as soon as
//! they get it, so Piggy keeps the time.

pub mod bluesky;
pub mod devto;
pub mod discord;
mod files;
pub mod mastodon;
pub mod telegram;
pub mod wordpress;

use std::{collections::HashMap, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use super::{
    Created, Failure, File, Look, MayGo, RemoteFile, Segment, Services, Submission, Written,
};
use crate::{
    channel::Stored,
    delivery::{self, Attempt, Content},
    id::Id,
};
use bluesky::Bluesky;
use devto::Devto;
use discord::Discord;
use mastodon::Mastodon;
use telegram::Telegram;
use wordpress::WordPress;

const DAY: i64 = 24 * 60 * 60;
/// How much earlier than Piggy sent it a post can be, in seconds, because no two clocks are the same.
const EARLY: i64 = 5 * 60;
/// How long after its time a post can come, in seconds: Piggy sends it late if it could not do it before.
const LATE: i64 = 20 * 60;

const CHANGED: &str = "has this article, but with another title, text or number of files.";

/// What the user enters to add an account.
#[derive(Deserialize)]
#[serde(tag = "network", rename_all = "lowercase")]
pub enum Form {
    Mastodon(mastodon::Form),
    Bluesky(bluesky::Form),
    Telegram(telegram::Form),
    Discord(discord::Form),
    Devto(devto::Form),
    WordPress(wordpress::Form),
}

/// What it takes to use an account. The database has it as JSON, and nobody else gets to see it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "network", rename_all = "lowercase")]
pub enum Login {
    Mastodon(mastodon::Login),
    Bluesky(bluesky::Login),
    Telegram(telegram::Login),
    Discord(discord::Login),
    Devto(devto::Login),
    WordPress(wordpress::Login),
}

/// What the user entered besides the secret, and whose login it is if that is not the account itself.
#[derive(Serialize)]
#[serde(untagged)]
pub enum Place {
    Server {
        server: Url,
    },
    Handle {
        handle: String,
    },
    Chat {
        bot: String,
        chat: String,
    },
    Link {
        link: String,
    },
    Site {
        server: Url,
        username: String,
    },
    /// The secret says everything.
    Nothing {},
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
    /// False if the rendered article differs, even when the visible text matches.
    pub same_markup: bool,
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
    /// That of an article.
    pub title: String,
}

impl Posted {
    /// Whether the markup, title, content warning and number of files match this part of a post.
    pub fn fits(&self, content: &Content, segment: &delivery::Segment) -> bool {
        let is_setting = |name: &str, text: &str| {
            let setting = content.settings.get(name).and_then(Value::as_str);
            words(text).eq(words(setting.unwrap_or_default()))
        };
        self.same_markup
            && self.files == segment.media.len()
            && is_setting("spoiler_text", &self.warning)
            && is_setting("title", &self.title)
    }

    pub fn has_text(&self, text: &str) -> bool {
        words(&self.text).eq(words(text))
    }

    fn is(&self, content: &Content) -> bool {
        let segment = content.segments.first();
        segment.is_some_and(|segment| self.has_text(&segment.text) && self.fits(content, segment))
    }
}

/// Which version of an article the draft of an attempt became: this one, its `rival`, or another one. The draft can have
/// got something else since, from the user or from an attempt that Piggy does not know any more. `posted` is the article
/// for comparing it with a version.
fn version(
    posted: impl Fn(&Content) -> Posted,
    content: &Content,
    rival: Option<&Content>,
) -> Look {
    let article = posted(content);
    if article.is(content) {
        return Look::Keyed(vec![article.part]);
    }
    if rival.is_some_and(|rival| posted(rival).is(rival)) {
        return Look::Rival(vec![article.part]);
    }
    let url = article.part.url;
    url.map_or(Look::Unsure(CHANGED), Look::Other)
}

/// The characters without white space, which the services move.
pub fn words(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter(|character| !character.is_whitespace())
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
        Form::Devto(form) => {
            let (login, stored) = devto::connect(services, form).await?;
            Ok((Login::Devto(login), stored))
        }
        Form::WordPress(form) => {
            let (login, stored) = wordpress::connect(services, form).await?;
            Ok((Login::WordPress(login), stored))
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
            Self::Devto(login) => Direct::Devto(Devto { services, login }),
            Self::WordPress(login) => Direct::WordPress(WordPress { services, login }),
        }
    }

    /// The name of the network in the catalog.
    pub fn network(&self) -> &'static str {
        match self {
            Self::Mastodon(_) => mastodon::PLATFORM,
            Self::Bluesky(_) => bluesky::PLATFORM,
            Self::Telegram(_) => telegram::PLATFORM,
            Self::Discord(_) => discord::PLATFORM,
            Self::Devto(_) => devto::PLATFORM,
            Self::WordPress(_) => wordpress::PLATFORM,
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
            Self::Devto(_) => Place::Nothing {},
            Self::WordPress(login) => Place::Site {
                server: login.server.clone(),
                username: login.username.clone(),
            },
        }
    }
}

/// An account with its login.
pub enum Direct<'a> {
    Mastodon(Mastodon<'a>),
    Bluesky(Bluesky<'a>),
    Telegram(Telegram<'a>),
    Discord(Discord<'a>),
    Devto(Devto<'a>),
    WordPress(WordPress<'a>),
}

impl Direct<'_> {
    /// The account as a channel, which is `known` already. Shows whether the login works.
    pub async fn channel(&self, known: &Stored) -> Result<Stored, Failure> {
        match self {
            Self::Mastodon(mastodon) => mastodon.channel().await,
            Self::Bluesky(bluesky) => bluesky.channel().await,
            Self::Telegram(telegram) => telegram.channel(known).await,
            Self::Discord(discord) => discord.channel().await,
            Self::Devto(devto) => devto.channel().await,
            Self::WordPress(wordpress) => wordpress.channel().await,
        }
    }

    /// See [`Client::upload`](super::Client::upload).
    pub async fn upload(&self, file: &File, may_go: &MayGo<'_>) -> Result<RemoteFile, Failure> {
        match self {
            Self::Mastodon(mastodon) => mastodon.upload(file).await,
            Self::Bluesky(bluesky) => bluesky.upload(file).await,
            // They get the file together with the post.
            Self::Telegram(_) | Self::Discord(_) => Ok(RemoteFile {
                id: file.name.clone(),
                ..RemoteFile::default()
            }),
            Self::Devto(devto) => devto.upload(file, may_go).await,
            Self::WordPress(wordpress) => wordpress.upload(file, may_go).await,
        }
    }

    /// See [`Client::file_owner`](super::Client::file_owner).
    pub fn file_owner(&self, channel: &Stored, key: Id) -> Option<String> {
        match self {
            Self::Devto(_) => Some(channel.remote_id.clone()),
            // The user can delete it from the site, so only another try gets the same one.
            Self::WordPress(_) => Some(format!("{} {key}", channel.remote_id)),
            _ => None,
        }
    }

    /// See [`Client::keep_present`](super::Client::keep_present).
    pub async fn keep_present(&self, files: &mut HashMap<Id, RemoteFile>) -> Result<(), Failure> {
        match self {
            Self::WordPress(wordpress) => wordpress.keep_present(files).await,
            _ => Ok(()),
        }
    }

    /// See [`Client::draft`](super::Client::draft).
    pub async fn draft(
        &self,
        submission: &Submission,
        may_go: &MayGo<'_>,
    ) -> Result<Option<Written>, Failure> {
        match self {
            Self::Devto(devto) => devto.draft(submission, may_go).await.map(Some),
            Self::WordPress(wordpress) => wordpress.draft(submission, may_go).await.map(Some),
            _ => Ok(None),
        }
    }

    pub fn has_drafts(&self) -> bool {
        matches!(self, Self::Devto(_) | Self::WordPress(_))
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
            Self::Devto(devto) => {
                may_go.await?;
                let part = devto.create(submission).await?;
                Ok(Created::Out(vec![part], None))
            }
            Self::WordPress(wordpress) => {
                may_go.await?;
                let part = wordpress.create(submission).await?;
                Ok(Created::Out(vec![part], None))
            }
        }
    }

    /// See [`Client::check`](super::Client::check).
    pub async fn check(
        &self,
        channel: &Stored,
        segments: &[Segment],
    ) -> Result<Option<String>, Failure> {
        match self {
            Self::Mastodon(_) | Self::Devto(_) | Self::WordPress(_) => Ok(None),
            Self::Bluesky(bluesky) => bluesky.prepare(segments).await.map(|()| None),
            Self::Telegram(telegram) => telegram.check(channel, segments).await,
            Self::Discord(discord) => discord.check(segments).await.map(|()| None),
        }
    }

    /// How long a thread waits between two posts.
    pub fn pause(&self) -> Duration {
        match self {
            Self::Telegram(telegram) => telegram.services.options.message_pause,
            Self::Discord(discord) => discord.services.options.message_pause,
            Self::Mastodon(_) | Self::Bluesky(_) | Self::Devto(_) | Self::WordPress(_) => {
                Duration::ZERO
            }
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
            Self::Devto(devto) => devto.look(attempt, rival).await,
            Self::WordPress(wordpress) => wordpress.look(attempt, rival).await,
        }
    }

    /// What there is to choose from for a setting. `tool` is one of the channel.
    pub async fn look_up(&self, tool: &str) -> Result<Value, Failure> {
        match (self, tool) {
            (Self::WordPress(wordpress), "categories") => wordpress.categories().await,
            _ => Err(Failure::refused("This channel cannot look that up.")),
        }
    }
}
