//! Tells the user when a post needs them, also while Piggy is closed. Every browser that wants to know gets a message
//! through the push service of its maker.
//!
//! This is a task of its own, which only reads what the publisher has stored. So it cannot hold up a post or change what
//! goes out. It notes what it tells before it sends it: after a crash, a message can be missing, but it never comes twice.

mod subscription;
mod web_push;

use std::{collections::HashSet, time::Duration};

use futures_util::future::join_all;
use piggy_rules::Service;
use reqwest::{
    Method, StatusCode,
    header::{AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE},
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use tokio::time::sleep;
use tracing::warn;
use unicode_segmentation::UnicodeSegmentation;
use url::Url;

use self::web_push::{Identity, Target};
use crate::{
    channel::{self, Channel},
    db::Name,
    delivery::{self, Delivery, OVERDUE, State},
    http::App,
    id::Id,
    post::{self, Post},
    sync::Entity,
    time::unix_now,
};
pub use subscription::{MAX_SUBSCRIPTION, status, turn_off, turn_on};

/// Whoever pressed the button so many seconds ago still sees on the page what became of the post.
const ON_THE_PAGE: i64 = 30;
/// If Piggy looks for a post in less than so many seconds, it may not have had a chance to find it yet: it was stopped, or
/// another post was going out.
const SOON: i64 = 5 * 60;
/// How long a push service keeps a message for a browser that it cannot reach, in seconds. Later, the user has probably
/// seen the problem somewhere else.
const KEEP: u32 = 24 * 60 * 60;
/// Longer than it takes to find out that a server cannot be reached.
const TIMEOUT: Duration = Duration::from_secs(15);
const LONGEST_PAUSE: Duration = Duration::from_secs(60 * 60);
/// In bytes, for each part of a message. A phone shows less.
const MAX_TEXT: usize = 250;

/// Why a delivery needs the user. The web app also counts posts that Piggy has only just begun to look for, and those
/// that wait for an account that the user has removed.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Failed,
    /// Only the user can find out what became of it, or Piggy cannot do it within an hour.
    Unclear,
    /// Only the beginning of a thread is out.
    Incomplete,
    /// It waits for its time, and the account does not accept the login.
    Blocked,
    /// It is time for a post on a manual channel, and the user publishes it there.
    Due,
}

struct Problem {
    /// The id of the delivery.
    id: Id,
    delivery: Delivery,
    channel: Channel,
    kind: Kind,
}

/// The ids of a delivery and of its request, and what is wrong. If another request goes wrong, or the same one in another
/// way, that is news.
type Key = (Id, Id, Kind);

/// What the service worker shows.
#[derive(Debug, PartialEq, Serialize)]
struct Message {
    title: String,
    body: String,
    /// A later message with the same one replaces this.
    tag: Id,
    /// The page to open.
    path: String,
}

/// Runs until it is dropped. It sleeps until something changes.
pub async fn run(app: &App) {
    let first_pause = Duration::from_secs(app.services.retry_delay() as u64);
    let mut pause = first_pause;
    loop {
        let is_done = tell(app).await.unwrap_or_else(|error| {
            warn!("cannot notify the user: {error:#}");
            false
        });
        if is_done {
            pause = first_pause;
            app.news.notified().await;
            sleep(app.services.notice_delay()).await;
        } else {
            sleep(pause).await;
            pause = (pause * 2).min(LONGEST_PAUSE);
        }
    }
}

/// Sends what the user does not know yet, one message after the other. A push service can take its time, so each message
/// is about what is wrong by then. Returns `false` if no push service can be reached, so that it has to be tried again.
pub async fn tell(app: &App) -> anyhow::Result<bool> {
    loop {
        let is_watched = app.latest_seq.receiver_count() > 0;
        let read = move |conn: &mut Connection| {
            let transaction = conn.transaction()?;
            let news = next(&transaction, is_watched)?;
            transaction.commit()?;
            Ok(news)
        };
        let Some(news) = app.db.call(read).await? else {
            return Ok(true);
        };
        let identity = Identity::read(&news.identity)?;
        let message = serde_json::to_vec(&news.message)?;
        // All at the same time: while one waits for the push service of another one, its session could end.
        let sending = news.browsers.iter();
        let sending = sending.map(|browser| send(app, browser, &identity, &message));
        let answers = join_all(sending).await.into_iter();
        let answers = answers.collect::<anyhow::Result<Vec<_>>>()?;
        let is_lost = !answers.contains(&Answer::Taken) && answers.contains(&Answer::Silent);
        let browsers = news.browsers.into_iter().zip(answers);
        let gone = browsers.filter(|(_, answer)| *answer == Answer::Gone);
        let gone: Vec<Url> = gone.map(|(browser, _)| browser.endpoint).collect();
        let store = move |conn: &mut Connection| {
            for endpoint in &gone {
                subscription::forget(conn, endpoint)?;
            }
            if is_lost {
                // Nobody knows of it yet. The next try looks again what is wrong then.
                let mut about = news.about.into_iter();
                about.try_for_each(|key| forget(conn, key))?;
            }
            Ok(())
        };
        app.db.call(store).await?;
        if is_lost {
            return Ok(false);
        }
    }
}

struct News {
    message: Message,
    /// What the user did not know before.
    about: Vec<Key>,
    browsers: Vec<Target>,
    identity: Vec<u8>,
}

/// The next message, if there is something to tell. Notes that the user knows what is in it.
fn next(conn: &Connection, is_watched: bool) -> rusqlite::Result<Option<News>> {
    let has_browsers = subscription::exist(conn)?;
    let identity = subscription::identity(conn)?;
    let Some(identity) = identity.filter(|_| has_browsers) else {
        return Ok(None);
    };
    let problems = problems(conn)?;
    let known = known(conn)?;
    forget_solved(conn, &known, &problems)?;
    let just_now = unix_now() - ON_THE_PAGE;
    let is_on_the_page = |problem: &Problem| {
        let Delivery {
            requested_at,
            due_at,
            ..
        } = problem.delivery;
        // Whoever wants a reminder for later can leave at once.
        let is_reminder = problem.kind == Kind::Due && due_at.is_some();
        is_watched && requested_at > just_now && !is_reminder
    };
    let news = problems
        .iter()
        .filter(|problem| !known.contains(&problem.key()));
    let (old, news): (Vec<_>, Vec<_>) =
        news.partition(|problem| is_on_the_page(problem) || problem.was_announced(&known));
    for problem in old {
        note(conn, problem)?;
    }
    let Some(first) = news.first() else {
        return Ok(None);
    };
    let is_about_it = |problem: &&Problem| problem.about() == first.about();
    let news: Vec<_> = news.iter().copied().filter(is_about_it).collect();
    for problem in &news {
        note(conn, problem)?;
    }
    let all: Vec<_> = problems.iter().filter(is_about_it).collect();
    Ok(Some(News {
        message: message(first, &all),
        about: news.into_iter().map(Problem::key).collect(),
        browsers: subscription::all(conn)?,
        identity,
    }))
}

/// Notes that the user knows what is wrong with the posts that they have just changed. They see it on the page, or have
/// said it themselves. But if one of the `moves` to another time came too late, that is news: the post was going to go out
/// before.
pub fn note_changed(
    conn: &Connection,
    changed: &[(Entity, Id)],
    moves: &[Id],
) -> rusqlite::Result<()> {
    if !subscription::exist(conn)? {
        return Ok(());
    }
    // Only these, because reading all that wait for an account would slow down every save.
    for (entity, id) in changed {
        let ids = match entity {
            Entity::Delivery => vec![*id],
            Entity::Post => delivery::ids_of_post(conn, *id)?,
            _ => continue,
        };
        for id in ids {
            let Some(delivery) = delivery::read(conn, id)? else {
                continue;
            };
            if delivery.state == State::Failed && moves.contains(&delivery.request) {
                continue;
            }
            if let Some(problem) = Problem::find(conn, id, delivery)? {
                note(conn, &problem)?;
            }
        }
    }
    Ok(())
}

/// Notes that the user knows that an account does not accept its login any more, because they have just tested it.
pub fn note_login(conn: &Connection, channel: Id) -> rusqlite::Result<()> {
    if !subscription::exist(conn)? {
        return Ok(());
    }
    let problems = problems(conn)?.into_iter();
    problems
        .filter(|problem| problem.kind == Kind::Blocked && problem.delivery.channel == channel)
        .try_for_each(|problem| note(conn, &problem))
}

/// Notes what is wrong now, and nothing else: while notifications were off, nobody kept track of what is over.
fn note_all(conn: &Connection) -> rusqlite::Result<()> {
    let problems = problems(conn)?;
    forget_solved(conn, &known(conn)?, &problems)?;
    problems.iter().try_for_each(|problem| note(conn, problem))
}

fn note(conn: &Connection, problem: &Problem) -> rusqlite::Result<()> {
    let (id, request, kind) = problem.key();
    let sql =
        "INSERT OR IGNORE INTO known_problem (delivery_id, request, kind) VALUES (?1, ?2, ?3)";
    conn.execute(sql, (id, request, Name(kind))).map(drop)
}

fn known(conn: &Connection) -> rusqlite::Result<HashSet<Key>> {
    conn.prepare("SELECT delivery_id, request, kind FROM known_problem")?
        .query_map((), |row| {
            Ok((row.get(0)?, row.get(1)?, row.get::<_, Name<_>>(2)?.0))
        })?
        .collect()
}

fn forget(conn: &Connection, (id, request, kind): Key) -> rusqlite::Result<()> {
    let sql = "DELETE FROM known_problem WHERE delivery_id = ?1 AND request = ?2 AND kind = ?3";
    conn.execute(sql, (id, request, Name(kind))).map(drop)
}

/// Forgets what is over, so that it is news if it comes back. That is not so for a post that Piggy looks for once more,
/// for example because the user wants it. It can find the same again.
fn forget_solved(
    conn: &Connection,
    known: &HashSet<Key>,
    problems: &[Problem],
) -> rusqlite::Result<()> {
    let now: HashSet<Key> = problems.iter().map(Problem::key).collect();
    for key @ (id, request, kind) in known.difference(&now) {
        let delivery = delivery::read(conn, *id)?;
        let is_open =
            |delivery: Delivery| delivery.state == State::Unknown && delivery.request == *request;
        if *kind != Kind::Unclear || !delivery.is_some_and(is_open) {
            forget(conn, *key)?;
        }
    }
    Ok(())
}

/// Everything that needs the user now.
fn problems(conn: &Connection) -> rusqlite::Result<Vec<Problem>> {
    let troubled = delivery::troubled(conn)?.into_iter();
    troubled
        .filter_map(|(id, delivery)| Problem::find(conn, id, delivery).transpose())
        .collect()
}

impl Problem {
    /// Looks whether something is wrong with a delivery.
    fn find(conn: &Connection, id: Id, delivery: Delivery) -> rusqlite::Result<Option<Self>> {
        let post = post::read(conn, delivery.post)?.filter(|post| post.deleted_at.is_none());
        let channel = channel::read(conn, delivery.channel)?;
        let (Some(post), Some(channel::Stored { channel, .. })) = (post, channel) else {
            return Ok(None);
        };
        let kind = Kind::of(&delivery, &channel, &post);
        Ok(kind.map(|kind| Self {
            id,
            delivery,
            channel,
            kind,
        }))
    }

    fn key(&self) -> Key {
        (self.id, self.delivery.request, self.kind)
    }

    /// The user has heard that the post would not go out, and its account still has no login. So Piggy did not even try.
    fn was_announced(&self, known: &HashSet<Key>) -> bool {
        self.kind == Kind::Failed
            && self.delivery.submitted_at.is_none()
            && is_locked_out(&self.channel)
            && known.contains(&(self.id, self.delivery.request, Kind::Blocked))
    }

    /// What its message is about, together with all others of the same: the post. But if an account does not accept the
    /// login any more, that is one problem, however many posts wait for it.
    fn about(&self) -> Id {
        match self.kind {
            Kind::Blocked => self.delivery.channel,
            _ => self.delivery.post,
        }
    }
}

impl Kind {
    /// `None` if Piggy goes on by itself, or if the user is done with it.
    fn of(delivery: &Delivery, channel: &Channel, post: &Post) -> Option<Self> {
        // The user can take the channel out of the post, and is done with it then.
        let is_chosen = post.channels.contains(&delivery.channel);
        let is_locked_out = is_locked_out(channel);
        let is_cut_off = (1..delivery.content.segments.len()).contains(&delivery.parts.len());
        match delivery.state {
            State::Failed if is_chosen => Some(Self::Failed),
            // Piggy stops looking if the user removes the account. That is no news for them.
            State::Unknown if channel.state == channel::State::Gone => None,
            // With a `check_at`, a backup was restored, and the publisher looks first whether it is time.
            State::Unknown if channel.is_manual() => {
                delivery.check_at.is_none().then_some(Self::Due)
            }
            State::Unknown if delivery.check_at.is_none() || is_locked_out || is_lost(delivery) => {
                Some(Self::Unclear)
            }
            State::Published if is_cut_off && delivery.check_at.is_none() && is_chosen => {
                Some(Self::Incomplete)
            }
            State::Pending if is_locked_out && !delivery.canceling => Some(Self::Blocked),
            _ => None,
        }
    }
}

/// An account that does not accept the login any more.
fn is_locked_out(channel: &Channel) -> bool {
    channel.service == Service::Direct && channel.state == channel::State::Reconnect
}

/// Piggy got no answer, and its next look for the post comes more than an hour after it was sent. That is clear right after
/// the last look, so nothing has to wake up later. If the user takes the post back, they see that there is no answer.
fn is_lost(delivery: &Delivery) -> bool {
    let sent_at = delivery.submitted_at.max(Some(delivery.requested_at));
    let too_late = sent_at.map(|at| at + OVERDUE);
    !delivery.canceling
        && delivery.check_at >= too_late
        && delivery.check_at > Some(unix_now() + SOON)
}

/// `all` are the problems of the same post or account.
fn message(first: &Problem, all: &[&Problem]) -> Message {
    match first.kind {
        Kind::Blocked => about_account(first.about(), &first.channel, all.len()),
        _ => about_post(first.about(), all),
    }
}

fn about_account(id: Id, channel: &Channel, waiting: usize) -> Message {
    let posts = match waiting {
        1 => "A scheduled post".into(),
        _ => format!("{waiting} scheduled posts"),
    };
    let title = format!("{posts} will not go out on {}", channel.platform_name());
    Message {
        title: shorten(&title),
        body: shorten(&channel.not_ready().unwrap_or_default()),
        tag: id,
        path: "/settings".into(),
    }
}

fn about_post(id: Id, problems: &[&Problem]) -> Message {
    let now = unix_now();
    // In the order of the first problem of each kind.
    let mut places: Vec<(&str, Vec<&str>)> = Vec::new();
    for problem in problems {
        let what = match problem.kind {
            Kind::Unclear if problem.delivery.due_at > Some(now) => "Maybe not scheduled on",
            Kind::Unclear => "Maybe not published on",
            Kind::Incomplete => "Published in part on",
            Kind::Due => "Time to post on",
            Kind::Failed | Kind::Blocked => "Not published on",
        };
        let platform = problem.channel.platform_name();
        match places.iter_mut().find(|(known, _)| *known == what) {
            Some((_, platforms)) if platforms.contains(&platform) => {}
            Some((_, platforms)) => platforms.push(platform),
            None => places.push((what, vec![platform])),
        }
    }
    let places = places
        .into_iter()
        .map(|(what, platforms)| format!("{what} {}", listed(&platforms)));
    let title = places.collect::<Vec<_>>().join(" · ");
    let segments = problems
        .iter()
        .flat_map(|problem| &problem.delivery.content.segments);
    let files = segments.clone().flat_map(|segment| &segment.media);
    let texts = segments.map(|segment| &segment.text);
    let mut texts = texts
        .chain(files.map(|file| &file.alt_text))
        .map(|text| shorten(text));
    Message {
        title: shorten(&title),
        body: texts
            .find(|text| !text.is_empty())
            .unwrap_or_else(|| "No text".into()),
        tag: id,
        path: format!("/drafts/{id}"),
    }
}

fn listed(names: &[&str]) -> String {
    match names {
        [names @ .., last] if !names.is_empty() => format!("{} and {last}", names.join(", ")),
        _ => names.concat(),
    }
}

/// The beginning of a text, in one line.
fn shorten(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let text = words.join(" ");
    if text.len() <= MAX_TEXT {
        return text;
    }
    let graphemes = text.grapheme_indices(true);
    let ends = graphemes.map(|(start, grapheme)| start + grapheme.len());
    let end = ends.take_while(|end| *end <= MAX_TEXT).last();
    format!("{}…", text[..end.unwrap_or_default()].trim_end())
}

/// What became of a message at a push service.
#[derive(PartialEq)]
enum Answer {
    /// The service has it, or may have it.
    Taken,
    /// The browser does not want messages any more.
    Gone,
    /// The service did not take it, and can take it later.
    Silent,
    Refused,
}

async fn send(
    app: &App,
    browser: &Target,
    identity: &Identity,
    message: &[u8],
) -> anyhow::Result<Answer> {
    let Target { endpoint, .. } = browser;
    // The whole address is a secret of the browser.
    let service = endpoint.host_str().unwrap_or_default();
    let signature = identity.sign(endpoint, app.public_url.origin(), unix_now())?;
    let request = app.services.request(Method::POST, endpoint.clone()).await;
    let request = request.map_err(|failure| anyhow::Error::msg(failure.message))?;
    let answer = request
        .timeout(TIMEOUT)
        .header(AUTHORIZATION, signature)
        .header(CONTENT_ENCODING, "aes128gcm")
        .header(CONTENT_TYPE, "application/octet-stream")
        .header("TTL", KEEP)
        // Otherwise a phone that lies on the table can get it hours later.
        .header("Urgency", "high")
        .body(browser.encrypt(message)?)
        .send()
        .await;
    let status = match answer {
        Ok(answer) => answer.status(),
        Err(error) if error.is_connect() => {
            warn!("cannot reach the push service {service}");
            return Ok(Answer::Silent);
        }
        Err(_) => {
            warn!("the push service {service} did not answer");
            return Ok(Answer::Taken);
        }
    };
    if status.is_success() {
        return Ok(Answer::Taken);
    }
    if matches!(status, StatusCode::NOT_FOUND | StatusCode::GONE) {
        return Ok(Answer::Gone);
    }
    warn!("the push service {service} did not take a message ({status})");
    let is_busy = status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS;
    Ok(if is_busy {
        Answer::Silent
    } else {
        Answer::Refused
    })
}
