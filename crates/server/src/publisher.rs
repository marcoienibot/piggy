//! Hands deliveries to the services, and finds out what became of them.
//!
//! Two rules keep it from publishing anything twice. It stores that it is going to send a post before it
//! sends it, and it never sends one again if the service may have it. It has no timer that keeps running:
//! it sleeps until something changes, or until it is time to ask for the outcome of a post.

mod check;
mod outcome;
mod search;
mod send;
mod unschedule;

use std::{collections::HashMap, sync::Arc, time::Duration};

use piggy_rules::Service;
use rusqlite::Connection;
use tokio::{
    sync::{Mutex, Notify, watch},
    task::JoinSet,
};
use tracing::error;

use crate::{
    auth::lock,
    connection,
    delivery::{self, Delivery, State, change},
    http::App,
    id::Id,
    services::{Cause, Failure},
    time::unix_now,
};
pub use check::check_now;

/// How many posts are sent at the same time. A long upload should not hold up the others.
const MAX_SENDING: usize = 4;
/// How long to wait when the database does not work.
const PAUSE: Duration = Duration::from_secs(60);

pub struct Publisher {
    changed: Notify,
    stopping: watch::Sender<bool>,
    /// Held while asking a service, so that a click does not ask the same thing again.
    asking: Mutex<()>,
    /// Since when a service does not answer questions about its posts.
    pub silent_since: std::sync::Mutex<HashMap<Service, i64>>,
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
    fn pause(&self, service: Service, has_answered: bool) -> i64 {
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
    Send { post: Id, service: Service },
    /// Takes posts back that the service has already.
    Unschedule(Service),
    /// Asks what became of posts.
    Check(Service),
}

/// Call this once at the start, before anybody can publish something new. Whatever was on its way when Piggy
/// stopped may have arrived, and the database can be a backup.
pub fn recover(conn: &mut Connection, lookup_delay: i64) -> rusqlite::Result<()> {
    let transaction = conn.transaction()?;
    // Somebody may have taken them back since.
    delivery::ask_about_scheduled(&transaction, unix_now())?;
    // It may have been sent already.
    for (id, delivery) in delivery::in_state(&transaction, State::Pending)? {
        delivery::doubt(&transaction, id, &delivery.attempt())?;
    }
    for (id, Delivery { request, .. }) in delivery::in_state(&transaction, State::Submitting)? {
        change(&transaction, id, request, State::Submitting, |delivery| {
            delivery.state = State::Unknown;
            delivery.check_at = Some(unix_now() + lookup_delay);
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
                    let is_send = |job: &Job| matches!(job, Job::Send { .. });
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
        let service = delivery.service;
        let job = match delivery.state {
            State::Pending => Job::Send {
                post: delivery.post,
                service,
            },
            State::Scheduled if delivery.canceling => Job::Unschedule(service),
            // Nobody waits for the outcome while no browser is there. But a post that may be lost is
            // always looked for.
            State::Scheduled | State::Published if !is_watched => continue,
            State::Scheduled | State::Published | State::Unknown => match delivery.check_at {
                Some(at) if at <= now => Job::Check(service),
                Some(at) => {
                    plan.next = Some(plan.next.map_or(at, |next: i64| next.min(at)));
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
async fn store(
    app: &App,
    work: impl Fn(&Connection) -> rusqlite::Result<()> + Clone + Send + 'static,
) {
    while let Err(error) = app.write(work.clone()).await {
        error!("cannot store the state of a post, trying again: {error:#}");
        tokio::time::sleep(PAUSE).await;
    }
}

/// Shows on the connection that its key does not work any more.
fn note_failure(conn: &Connection, service: Service, failure: &Failure) -> rusqlite::Result<()> {
    if failure.cause == Cause::Unauthorized {
        connection::set_error(conn, service, &failure.message)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_that_does_not_answer_is_asked_less_and_less() {
        let publisher = Publisher::default();
        let mut pauses = Vec::new();
        for silence in [0, 60, 600, 100_000] {
            publisher.pause(Service::Buffer, false);
            lock(&publisher.silent_since).insert(Service::Buffer, unix_now() - silence);
            pauses.push(publisher.pause(Service::Buffer, false));
        }
        assert_eq!(pauses, [60, 60, 300, 21_600]);
        assert_eq!(publisher.pause(Service::Postiz, false), 60);
        publisher.pause(Service::Buffer, true);
        assert_eq!(publisher.pause(Service::Buffer, false), 60);
    }

    #[test]
    fn there_is_only_a_timer_if_something_is_waiting() {
        let (post, other) = (Id::new(), Id::new());
        let open = |post, state, canceling, check_at| delivery::Open {
            post,
            service: Service::Buffer,
            state,
            canceling,
            check_at,
        };
        let now = 1_000;
        let send = Job::Send {
            post,
            service: Service::Buffer,
        };
        let check = Job::Check(Service::Buffer);
        let unschedule = Job::Unschedule(Service::Buffer);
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
        ] {
            let plan = plan(&deliveries, now, is_watched);
            assert_eq!((plan.jobs, plan.next), (jobs, next));
        }
    }
}
