//! Hands deliveries to the services, and finds out what became of them.
//!
//! Two rules keep it from publishing anything twice. It stores that it is going to send a post before it
//! sends it, and it never sends one again if the service may have it. It has no timer that keeps running:
//! it sleeps until something changes, or until it is time to send a post to a network or to ask for the outcome of one.

mod check;
mod outcome;
mod search;
mod send;
mod unschedule;

use std::{collections::HashMap, sync::Arc, time::Duration};

use rusqlite::Connection;
use tokio::{
    sync::{Mutex, Notify, watch},
    task::JoinSet,
};
use tracing::error;

use crate::{
    account,
    auth::lock,
    channel::{self, Stored},
    connection,
    delivery::{self, Attempt, Content, Delivery, State, change},
    http::App,
    id::Id,
    services::{Client, Failure, Login, Look, Outlet},
    time::unix_now,
};
pub use check::check_now;

/// How many posts are sent at the same time. A long upload should not hold up the others. Nothing is sent to a manual
/// channel, so those do not count.
const MAX_SENDING: usize = 4;
/// The longest sleep while a post is waiting for its time, in seconds. The clock of a sleep stands still while the
/// computer is suspended, and the one on the wall can be corrected.
const NAP: i64 = 60;
/// How long to wait when the database does not work.
const PAUSE: Duration = Duration::from_secs(60);

pub struct Publisher {
    changed: Notify,
    stopping: watch::Sender<bool>,
    /// Held while asking a service, so that a click does not ask the same thing again.
    asking: Mutex<()>,
    /// Since when a service does not answer questions about its posts.
    pub silent_since: std::sync::Mutex<HashMap<Outlet, i64>>,
}

impl Default for Publisher {
    fn default() -> Self {
        Self {
            changed: Notify::new(),
            stopping: watch::Sender::new(false),
            asking: Mutex::default(),
            silent_since: std::sync::Mutex::default(),
        }
    }
}

impl Publisher {
    /// Makes it look whether there is something to do.
    pub fn wake(&self) {
        self.changed.notify_one();
    }

    /// Lets it finish the requests that create posts, and nothing else.
    pub fn stop(&self) {
        self.stopping.send_replace(true);
    }

    /// Notes whether a service answered a question about its posts. Returns how long to wait before asking it
    /// again if it did not, in seconds.
    fn pause(&self, service: Outlet, has_answered: bool) -> i64 {
        let now = unix_now();
        let mut silent_since = lock(&self.silent_since);
        if has_answered {
            silent_since.remove(&service);
            return 0;
        }
        outcome::pause_after(now - *silent_since.entry(service).or_insert(now))
    }

    fn is_stopping(&self) -> bool {
        *self.stopping.borrow()
    }

    async fn stopped(&self) {
        let mut stopping = self.stopping.subscribe();
        // The sender is in `self`, so this cannot fail.
        let _ = stopping.wait_for(|stopping| *stopping).await;
    }
}

/// Different jobs run at the same time, and the same one never does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Job {
    /// Sends a post to the channels of a service that are waiting for it.
    Send { post: Id, service: Outlet },
    /// Takes posts back that the service has already.
    Unschedule(Outlet),
    /// Asks what became of posts.
    Check(Outlet),
}

/// Call this once at the start, before anybody can publish something new. Whatever was on its way when Piggy
/// stopped may have arrived, and the database can be a backup.
pub fn recover(conn: &mut Connection, lookup_delay: i64) -> rusqlite::Result<()> {
    let transaction = conn.transaction()?;
    // Somebody may have taken them back since.
    delivery::ask_about_scheduled(&transaction, unix_now(), None)?;
    // It may have been sent already.
    for (id, delivery) in delivery::in_state(&transaction, State::Pending)? {
        let channel = channel::read(&transaction, delivery.channel)?;
        let is_only_here = channel.is_some_and(|stored| {
            let outlet = stored.outlet();
            outlet.is_manual() || delivery.is_kept(outlet, unix_now())
        });
        if !is_only_here {
            delivery::doubt(&transaction, id, &delivery.attempt())?;
        }
    }
    for (id, delivery) in delivery::in_state(&transaction, State::Submitting)? {
        let Delivery {
            request, channel, ..
        } = delivery;
        let outlet = channel::read(&transaction, channel)?.map(|stored| stored.outlet());
        change(&transaction, id, request, State::Submitting, |delivery| {
            if let Some(network) = outlet.filter(|outlet| !outlet.can_look()) {
                let reason = "Piggy was stopped while it sent this.";
                delivery.may_have_arrived(reason, network);
                return;
            }
            let look_at = Some(unix_now() + lookup_delay);
            if !delivery.parts.is_empty() {
                delivery.has_stopped(
                    "Piggy was stopped while it sent the thread, so it looks whether the next post arrived.",
                    true,
                    look_at,
                );
                return;
            }
            delivery.state = State::Unknown;
            delivery.check_at = look_at;
            delivery.error = Some(
                "Piggy was stopped while it sent this post, so it looks whether the post arrived."
                    .into(),
            );
        })?;
    }
    transaction.commit()
}

/// Runs until [`Publisher::stop`].
pub async fn run(app: Arc<App>) {
    let mut jobs = JoinSet::new();
    let mut running = HashMap::new();
    loop {
        let next = match app.db.call(|conn| delivery::open(conn)).await {
            Ok(open) => {
                let is_watched = app.latest_seq.receiver_count() > 0;
                let plan = plan(&open, unix_now(), is_watched);
                for job in plan.jobs {
                    let is_send = |job: &Job| matches!(job, Job::Send { service, .. } if !service.is_manual());
                    let sending = running.values().filter(|job| is_send(job)).count();
                    let is_running = running.values().any(|other| *other == job);
                    if !is_running && !(is_send(&job) && sending >= MAX_SENDING) {
                        let task = jobs.spawn(work(app.clone(), job));
                        running.insert(task.id(), job);
                    }
                }
                plan.next
                    .map(|at| Duration::from_secs((at - unix_now()).max(0) as u64))
            }
            Err(error) => {
                error!("cannot read the deliveries: {error:#}");
                Some(PAUSE)
            }
        };
        let timer = async {
            match next {
                Some(wait) => tokio::time::sleep(wait).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = app.publisher.changed.notified() => {}
            () = timer => {}
            Some(done) = jobs.join_next_with_id() => match done {
                Ok((task, ())) => {
                    running.remove(&task);
                }
                // It stays in `running`, because nobody knows how far it got.
                Err(error) => error!("publishing failed: {error}"),
            },
            () = app.publisher.stopped() => break,
        }
    }
    while jobs.join_next().await.is_some() {}
}

struct Plan {
    jobs: Vec<Job>,
    /// When there is something to do if nothing happens before.
    next: Option<i64>,
}

fn plan(open: &[delivery::Open], now: i64, is_watched: bool) -> Plan {
    let mut plan = Plan {
        jobs: Vec::new(),
        next: None,
    };
    for delivery in open {
        let service = delivery.outlet;
        let mut wait = |at: i64| plan.next = Some(plan.next.map_or(at, |next: i64| next.min(at)));
        let job = match delivery.state {
            State::Pending if delivery.check_at > Some(now) => {
                wait(delivery.check_at.unwrap_or(now).min(now + NAP));
                continue;
            }
            State::Pending => Job::Send {
                post: delivery.post,
                service,
            },
            State::Scheduled if delivery.canceling => Job::Unschedule(service),
            // Nobody waits for the outcome while no browser is there. But a post that may be lost is
            // always looked for, and so is the next post of a thread that Piggy publishes by itself.
            State::Scheduled | State::Published if !is_watched && !service.is_direct() => continue,
            State::Scheduled | State::Published | State::Unknown => match delivery.check_at {
                Some(at) if at <= now => Job::Check(service),
                Some(at) => {
                    wait(at);
                    continue;
                }
                None => continue,
            },
            _ => continue,
        };
        if !plan.jobs.contains(&job) {
            plan.jobs.push(job);
        }
    }
    plan
}

async fn work(app: Arc<App>, job: Job) {
    let result = match job {
        Job::Send { post, service } => send::send(&app, post, service).await,
        Job::Unschedule(service) => unschedule::unschedule(&app, service).await,
        // The deliveries say if it did not work.
        Job::Check(service) => check::check(&app, service, false).await.map(drop),
    };
    if let Err(error) = result {
        error!("cannot store the state of a post: {error:#}");
        // The job is due again as soon as it ends.
        tokio::select! {
            () = tokio::time::sleep(PAUSE) => {}
            () = app.publisher.stopped() => {}
        }
    }
}

/// Stores something that must not get lost, however long that takes.
async fn store<T: Send + 'static>(
    app: &App,
    work: impl Fn(&Connection) -> rusqlite::Result<T> + Clone + Send + 'static,
) -> T {
    loop {
        match app.write(work.clone()).await {
            Ok(result) => return result,
            Err(error) => error!("cannot store the state of a post, trying again: {error:#}"),
        }
        tokio::time::sleep(PAUSE).await;
    }
}

/// Shows on the connection or the account that its login does not work any more, unless it has another one by now.
fn note_failure(
    conn: &Connection,
    service: Outlet,
    login: &Login,
    failure: &Failure,
) -> rusqlite::Result<()> {
    if !failure.is_locked_out || connection::login(conn, service)?.as_ref() != Some(login) {
        return Ok(());
    }
    match service {
        Outlet::Service(service) => connection::set_error(conn, service, &failure.message),
        Outlet::Direct { channel, .. } => account::has_no_access(conn, channel, &failure.message),
    }
}

/// Looks for an attempt at a delivery, or for another version of it, the `rival`. If its draft is gone, a later attempt
/// can have made another one. Piggy only does not know about that after a backup was restored, which leaves a doubt. Then
/// it looks for the latest attempt instead, without an id. Also returns the id of the draft that is gone.
async fn look(
    client: &Client<'_>,
    channel: &Stored,
    delivery: &Delivery,
    attempt: &mut Attempt,
    rival: Option<&Content>,
) -> Result<(Look, Option<String>), Failure> {
    let look = client.look(channel, delivery.post, attempt, rival).await?;
    if !matches!(look, Look::Gone) {
        return Ok((look, None));
    }
    let gone = attempt.draft.take().map(|draft| draft.id);
    if delivery.state == State::Pending && !delivery.is_in_doubt() {
        return Ok((look, gone));
    }
    *attempt = Attempt {
        content: delivery.content.clone(),
        draft: None,
        ..delivery.attempt()
    };
    let look = client.look(channel, delivery.post, attempt, None).await?;
    Ok((look, gone))
}

/// Why a look for a delivery counts for nothing, if that is so. Another post that is going out on the account can be
/// online already, and Piggy does not know its id yet. That is no problem if Piggy looks for an id, and not for a text.
/// `look` is what it found for the `attempt`, if there was an answer.
fn interference(
    conn: &Connection,
    id: Id,
    network: Outlet,
    attempt: &Attempt,
    look: Option<&Look>,
) -> rusqlite::Result<Option<Failure>> {
    let is_known = matches!(
        look,
        Some(Look::Keyed(_) | Look::Rival(_) | Look::Gone | Look::Other(_) | Look::Unsure(_))
    );
    let by_id = network.takes_ids() || is_known;
    let compares = network.can_look() && !by_id;
    // A service can take long, so there Piggy does not wait for a post with another text.
    let like = (!network.is_direct()).then_some(attempt);
    let is_so = compares && delivery::is_sending_other(conn, id, like)?;
    let message = || format!("Another post is going out on {network} at the moment.");
    Ok(is_so.then(|| Failure::unclear(message())))
}

#[cfg(test)]
mod tests {
    use piggy_rules::Service;

    use super::*;

    #[test]
    fn a_service_that_does_not_answer_is_asked_less_and_less() {
        let publisher = Publisher::default();
        let buffer = Service::Buffer.into();
        let mut pauses = Vec::new();
        for silence in [0, 60, 600, 100_000] {
            publisher.pause(buffer, false);
            lock(&publisher.silent_since).insert(buffer, unix_now() - silence);
            pauses.push(publisher.pause(buffer, false));
        }
        assert_eq!(pauses, [60, 60, 300, 21_600]);
        assert_eq!(publisher.pause(Service::Postiz.into(), false), 60);
        publisher.pause(buffer, true);
        assert_eq!(publisher.pause(buffer, false), 60);
    }

    #[test]
    fn there_is_only_a_timer_if_something_is_waiting() {
        let (post, other) = (Id::new(), Id::new());
        let buffer = Service::Buffer.into();
        let mastodon = Outlet::new(Service::Direct, Id::new(), "mastodon");
        let open = |post, state, canceling, check_at| delivery::Open {
            post,
            outlet: buffer,
            state,
            canceling,
            check_at,
        };
        let now = 1_000;
        let send = Job::Send {
            post,
            service: buffer,
        };
        let check = Job::Check(buffer);
        let unschedule = Job::Unschedule(buffer);
        for (deliveries, is_watched, jobs, next) in [
            (vec![], true, vec![], None),
            (
                vec![
                    open(post, State::Pending, false, None),
                    open(post, State::Pending, false, None),
                    open(other, State::Submitting, false, None),
                ],
                false,
                vec![send],
                None,
            ),
            // One request asks about all of them.
            (
                vec![
                    open(post, State::Scheduled, false, Some(1_000)),
                    open(other, State::Scheduled, false, Some(900)),
                    open(other, State::Scheduled, false, Some(1_200)),
                    open(other, State::Scheduled, false, Some(1_100)),
                ],
                true,
                vec![check],
                Some(1_100),
            ),
            // Nobody waits for these.
            (
                vec![
                    open(post, State::Scheduled, false, Some(1_000)),
                    open(other, State::Scheduled, false, Some(1_200)),
                ],
                false,
                vec![],
                None,
            ),
            (
                vec![
                    open(post, State::Scheduled, true, Some(1_200)),
                    open(other, State::Unknown, false, Some(1_100)),
                    open(other, State::Unknown, false, None),
                ],
                false,
                vec![unschedule],
                Some(1_100),
            ),
            // Piggy keeps these itself, and does not sleep for long.
            (
                vec![
                    open(post, State::Pending, false, Some(1_000)),
                    open(other, State::Pending, false, Some(1_030)),
                ],
                false,
                vec![send],
                Some(1_030),
            ),
            (
                vec![open(other, State::Pending, false, Some(100_000))],
                false,
                vec![],
                Some(1_000 + NAP),
            ),
            // The next post of a thread may be lost, and no service watches it.
            (
                vec![delivery::Open {
                    outlet: mastodon,
                    ..open(post, State::Published, false, Some(1_000))
                }],
                false,
                vec![Job::Check(mastodon)],
                None,
            ),
        ] {
            let plan = plan(&deliveries, now, is_watched);
            assert_eq!((plan.jobs, plan.next), (jobs, next));
        }
    }
}
