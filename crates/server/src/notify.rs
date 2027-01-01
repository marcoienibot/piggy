//! Tells the user when a post needs them, also while Piggy is closed. Every browser that wants to know gets a message
//! through the push service of its maker.
//!
//! This is a task of its own, which only reads what the publisher has stored. So it cannot hold up a post or change what
//! goes out. It notes what it tells before it sends it: after a crash, a message can be missing, but it never comes twice.

mod subscription;
mod web_push;

use std::{collections::HashSet, time::Duration};

use piggy_rules::Service;
use reqwest::{
    Method, StatusCode,
    header::{AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE},
};
use rusqlite::Connection;
use serde::Serialize;
use tokio::time::sleep;
use tracing::warn;
use unicode_segmentation::UnicodeSegmentation;

use self::web_push::{Identity, Target};
use crate::{
    channel::{self, Channel},
    delivery::{self, Delivery, State},
    http::App,
    id::Id,
    post::{self, Post},
    time::unix_now,
};
pub use subscription::{MAX_SUBSCRIPTION, status, turn_off, turn_on};

/// Whoever pressed the button so many seconds ago still sees on the page what became of the post.
const ON_THE_PAGE: i64 = 30;
/// How long a push service keeps a message for a browser that it cannot reach, in seconds. Later, the user has probably
/// seen the problem somewhere else.
const KEEP: u32 = 24 * 60 * 60;
/// Longer than it takes to find out that a server cannot be reached.
const TIMEOUT: Duration = Duration::from_secs(15);
const LONGEST_PAUSE: Duration = Duration::from_secs(60 * 60);
/// In bytes, for each part of a message. A phone shows less.
const MAX_TEXT: usize = 250;

/// Why nothing happens any more with a delivery unless the user does something. The web app decides the same in
/// `needsAttention` and `isBlocked`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Failed,
    /// Only the user can find out what became of it.
    Unclear,
    /// Only the beginning of a thread is out.
    Incomplete,
    /// It waits for its time, and the account does not accept the login.
    Blocked,
}

struct Problem {
    /// The id of the delivery.
    id: Id,
    delivery: Delivery,
    channel: Channel,
    kind: Kind,
}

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

/// Sends what the user does not know yet. Returns `false` if no push service can be reached, so that it has to be tried
/// again.
pub async fn tell(app: &App) -> anyhow::Result<bool> {
    let is_watched = app.latest_seq.receiver_count() > 0;
    let read = move |conn: &mut Connection| {
        let transaction = conn.transaction()?;
        let round = prepare(&transaction, is_watched)?;
        transaction.commit()?;
        Ok(round)
    };
    let Some(round) = app.db.call(read).await? else {
        return Ok(true);
    };
    let identity = Identity::read(&round.identity)?;
    let messages = round.messages.iter().map(serde_json::to_vec);
    let messages = messages.collect::<Result<Vec<_>, _>>()?;
    let (mut has_arrived, mut is_silent) = (false, false);
    for browser in round.browsers {
        for message in &messages {
            match send(app, &browser, &identity, message).await? {
                Answer::Taken => has_arrived = true,
                Answer::Refused => {}
                Answer::Gone => {
                    let endpoint = browser.endpoint.clone();
                    let forget = move |conn: &mut _| subscription::forget(conn, &endpoint);
                    app.db.call(forget).await?;
                    break;
                }
                // One that does not answer must not hold up the others for long.
                Answer::Silent => {
                    is_silent = true;
                    break;
                }
            }
        }
    }
    let is_done = has_arrived || !is_silent;
    if !is_done {
        // Nobody knows of it yet. The next round looks again what is wrong then.
        app.db
            .call(move |conn| round.news.iter().try_for_each(|id| forget(conn, *id)))
            .await?;
    }
    Ok(is_done)
}

struct Round {
    messages: Vec<Message>,
    browsers: Vec<Target>,
    identity: Vec<u8>,
    /// The deliveries that the messages are about.
    news: Vec<Id>,
}

/// Notes that the user knows of every problem that there is, and returns what to send for that.
fn prepare(conn: &Connection, is_watched: bool) -> rusqlite::Result<Option<Round>> {
    if !subscription::exist(conn)? {
        return Ok(None);
    }
    let problems = problems(conn)?;
    let mut news = note(conn, &problems, &[])?;
    let just_now = unix_now() - ON_THE_PAGE;
    let is_on_the_page = |problem: &Problem| is_watched && problem.delivery.requested_at > just_now;
    for problem in problems.iter().filter(|problem| is_on_the_page(problem)) {
        news.remove(&problem.id);
    }
    let messages = messages(&problems, &news);
    let identity = subscription::identity(conn)?.filter(|_| !messages.is_empty());
    let Some(identity) = identity else {
        return Ok(None);
    };
    Ok(Some(Round {
        messages,
        browsers: subscription::all(conn)?,
        identity,
        news: news.into_iter().collect(),
    }))
}

/// The problems that the user has not been told about. Call this before a change that the user makes, and
/// [`note_others`] after it.
pub fn untold(conn: &Connection) -> rusqlite::Result<Vec<Id>> {
    if !subscription::exist(conn)? {
        return Ok(Vec::new());
    }
    let known = known(conn)?;
    let ids = problems(conn)?.into_iter().map(|problem| problem.id);
    Ok(ids.filter(|id| !known.contains(id)).collect())
}

/// Notes that the user knows of every problem except the `untold` ones. What comes from a change of their own, they see on
/// the page.
pub fn note_others(conn: &Connection, untold: &[Id]) -> rusqlite::Result<()> {
    if subscription::exist(conn)? {
        note(conn, &problems(conn)?, untold)?;
    }
    Ok(())
}

fn note_all(conn: &Connection) -> rusqlite::Result<()> {
    note(conn, &problems(conn)?, &[]).map(drop)
}

/// Notes that the user knows of these problems, and returns the ones that were news. Those that are over are forgotten, so
/// they are news if they come back.
fn note(conn: &Connection, problems: &[Problem], untold: &[Id]) -> rusqlite::Result<HashSet<Id>> {
    let now: HashSet<Id> = problems.iter().map(|problem| problem.id).collect();
    let known = known(conn)?;
    for id in known.difference(&now) {
        forget(conn, *id)?;
    }
    let mut news = &now - &known;
    news.retain(|id| !untold.contains(id));
    for id in &news {
        conn.execute("INSERT INTO known_problem (delivery_id) VALUES (?1)", [id])?;
    }
    Ok(news)
}

fn known(conn: &Connection) -> rusqlite::Result<HashSet<Id>> {
    conn.prepare("SELECT delivery_id FROM known_problem")?
        .query_map((), |row| row.get(0))?
        .collect()
}

fn forget(conn: &Connection, id: Id) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM known_problem WHERE delivery_id = ?1", [id])
        .map(drop)
}

/// Everything that needs the user now.
fn problems(conn: &Connection) -> rusqlite::Result<Vec<Problem>> {
    let mut problems = Vec::new();
    for (id, delivery) in delivery::troubled(conn)? {
        let post = post::read(conn, delivery.post)?.filter(|post| post.deleted_at.is_none());
        let channel = channel::read(conn, delivery.channel)?;
        let (Some(post), Some(channel::Stored { channel, .. })) = (post, channel) else {
            continue;
        };
        if let Some(kind) = Kind::of(&delivery, &channel, &post) {
            problems.push(Problem {
                id,
                delivery,
                channel,
                kind,
            });
        }
    }
    Ok(problems)
}

impl Kind {
    /// `None` if Piggy goes on by itself, or if the user is done with it.
    fn of(delivery: &Delivery, channel: &Channel, post: &Post) -> Option<Self> {
        // The user can take the channel out of the post, and is done with it then.
        let is_chosen = post.channels.contains(&delivery.channel);
        // An account that the user has removed is no news for them.
        let is_locked_out =
            channel.service == Service::Direct && channel.state == channel::State::Reconnect;
        let is_cut_off = (1..delivery.content.segments.len()).contains(&delivery.parts.len());
        match delivery.state {
            State::Failed if is_chosen => Some(Self::Failed),
            State::Unknown if delivery.check_at.is_none() || is_locked_out => Some(Self::Unclear),
            State::Published if is_cut_off && delivery.check_at.is_none() && is_chosen => {
                Some(Self::Incomplete)
            }
            State::Pending if is_locked_out && !delivery.canceling => Some(Self::Blocked),
            _ => None,
        }
    }
}

/// One for each post that has news, about all of its problems. But if an account does not accept the login any more, that
/// is one problem, however many posts wait for it.
fn messages(problems: &[Problem], news: &HashSet<Id>) -> Vec<Message> {
    let mut groups: Vec<(Id, Vec<&Problem>)> = Vec::new();
    for problem in problems {
        let about = match problem.kind {
            Kind::Blocked => problem.delivery.channel,
            _ => problem.delivery.post,
        };
        match groups.iter_mut().find(|(id, _)| *id == about) {
            Some((_, group)) => group.push(problem),
            None => groups.push((about, vec![problem])),
        }
    }
    groups.retain(|(_, group)| group.iter().any(|problem| news.contains(&problem.id)));
    let messages = groups.into_iter().map(|(about, group)| match group[0] {
        Problem {
            kind: Kind::Blocked,
            channel,
            ..
        } => about_account(about, channel, group.len()),
        _ => about_post(about, &group),
    });
    messages.collect()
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
    let mut texts = segments.map(|segment| shorten(&segment.text));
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
