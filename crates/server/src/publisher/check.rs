//! Asks the services what became of posts.

use std::sync::Arc;

use axum::{extract, http::StatusCode};
use rusqlite::Connection;

use super::{interference, look, note_failure, search::Verdict};
use crate::{
    channel::{self, Stored},
    connection,
    delivery::{self, Delivery, State, change},
    http::{ApiError, App},
    id::Id,
    services::{Client, Failure, Known, Login, Look, Outlet},
    time::unix_now,
};

/// How long until the next look for a post, if another one was going out on its account. In seconds.
const BUSY: i64 = 60;

const GONE: &str =
    "This channel is not connected any more, so Piggy cannot find out what became of this post.";

/// `POST /api/deliveries/check`
pub async fn check_now(
    extract::State(app): extract::State<Arc<App>>,
) -> Result<StatusCode, ApiError> {
    let mut outlets = Vec::new();
    for delivery in app.db.call(|conn| delivery::open(conn)).await? {
        if !outlets.contains(&delivery.outlet) {
            outlets.push(delivery.outlet);
        }
    }
    let mut result = Ok(());
    for outlet in outlets {
        result = result.and(check(&app, outlet, true).await?);
    }
    // A post that is still there may be one that the user wanted to take back.
    app.publisher.wake();
    match result {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(failure) => Err(ApiError::new(StatusCode::BAD_GATEWAY, failure.message)),
    }
}

/// Asks a service about the posts that it is time for. If the user wants to know, that is everything that
/// could have gone out. The inner error is for the user.
pub async fn check(
    app: &App,
    service: Outlet,
    is_wanted: bool,
) -> anyhow::Result<Result<(), Failure>> {
    let _asking = app.publisher.asking.lock().await;
    let now = unix_now();
    let lookup_delay = app.services.lookup_delay();
    let is_time = move |delivery: &Delivery| {
        let is_due = delivery.check_at.is_some_and(|at| at <= now);
        let is_worth_it = match delivery.state {
            // The service has it, or not. The user wants to take it back, maybe right before it goes out.
            State::Unknown if delivery.canceling && delivery.remote_id.is_some() => true,
            // The service may still be working on the request, and Piggy looks soon anyway.
            State::Unknown => delivery
                .check_at
                .map_or(service.can_look(), |at| at > now + lookup_delay),
            _ => delivery.time() <= now,
        };
        is_due || (is_wanted && is_worth_it)
    };
    let read = move |conn: &mut Connection| {
        let mut deliveries = delivery::of_outlet(conn, State::Scheduled, service)?;
        deliveries.retain(|(_, delivery, _)| !delivery.canceling);
        deliveries.extend(delivery::of_outlet(conn, State::Unknown, service)?);
        deliveries.extend(delivery::unfinished(conn, service)?);
        deliveries.retain(|(_, delivery, _)| is_time(delivery));
        Ok((deliveries, connection::login(conn, service)?))
    };
    let (deliveries, login) = app.db.call(read).await?;
    // The account of now may be another one, which does not have the posts of a channel that is gone.
    let (gone, deliveries): (Vec<_>, Vec<_>) =
        deliveries.into_iter().partition(|(_, _, channel)| {
            login.is_none() || channel.channel.state == channel::State::Gone
        });
    if !gone.is_empty() {
        give_up(app, service, gone).await?;
    }
    let Some(login) = login.filter(|_| !deliveries.is_empty()) else {
        return Ok(Ok(()));
    };
    let client = app.services.client(login.clone());
    // A network publishes at once, so there is nothing to ask it about a post that arrived.
    let (known, lost): (Vec<_>, Vec<_>) = deliveries
        .into_iter()
        .partition(|(_, delivery, _)| delivery.remote_id.is_some() && !service.is_direct());
    let mut result = ask(app, &client, &login, service, known).await?;
    for (id, delivery, channel) in lost {
        result = result.and(find(app, &client, &login, id, delivery, &channel).await?);
    }
    Ok(result)
}

/// Leaves it to the user to find out what became of posts.
async fn give_up(
    app: &App,
    service: Outlet,
    deliveries: Vec<(Id, Delivery, Stored)>,
) -> anyhow::Result<()> {
    app.write(move |conn| {
        for (id, before, _) in &deliveries {
            change(conn, *id, before.request, before.state, |delivery| {
                let now = unix_now();
                if delivery.state == State::Published {
                    delivery.is_unfinished(GONE);
                    return;
                }
                // The backup did not have this channel, so nobody knew that the user publishes there by hand.
                if service.is_manual() {
                    delivery.starts_over();
                    return;
                }
                // The user is asked already, and knows from that what happened.
                if delivery.state == State::Unknown && delivery.check_at.is_none() {
                    return;
                }
                // Somebody can connect the channel again until it is due.
                if delivery.is_waiting(now) {
                    delivery.check_at = delivery.next_check(now);
                    return;
                }
                // Nobody looked for it.
                if service.can_look() {
                    let attempt = delivery.attempt();
                    delivery.may_turn_up(attempt);
                }
                delivery.is_unclear(GONE, service);
            })?;
        }
        Ok(())
    })
    .await
}

/// Asks about the posts that the service has, all in one request.
async fn ask(
    app: &App,
    client: &Client<'_>,
    login: &Login,
    service: Outlet,
    deliveries: Vec<(Id, Delivery, Stored)>,
) -> anyhow::Result<Result<(), Failure>> {
    if deliveries.is_empty() {
        return Ok(Ok(()));
    }
    let posts = deliveries.iter().map(|(_, delivery, _)| delivery.into());
    let posts: Vec<Known> = posts.collect();
    let statuses = client.statuses(&posts).await;
    let result = statuses.as_ref().map(drop).map_err(Clone::clone);
    let pause = app.publisher.pause(service, statuses.is_ok());
    let login = login.clone();
    app.write(move |conn| {
        let now = unix_now();
        for (index, (id, before, _)) in deliveries.iter().enumerate() {
            change(
                conn,
                *id,
                before.request,
                before.state,
                |delivery| match &statuses {
                    Ok(statuses) => delivery.update(&statuses[index], service, now),
                    Err(failure) if delivery.state == State::Unknown && delivery.canceling => {
                        delivery.may_be_gone(service, failure, pause);
                    }
                    Err(failure) if delivery.state == State::Published => {
                        delivery.may_be_unfinished(failure, now);
                    }
                    // Piggy only wanted to be sure that it is still there.
                    Err(failure) if delivery.is_waiting(now) => {
                        let again = Some(now + pause).max(failure.retry_at());
                        delivery.check_at = delivery.next_check(now).min(again);
                    }
                    Err(failure) => {
                        delivery.check_at = delivery.next_check(now).max(failure.retry_at());
                        delivery.error = Some(format!(
                            "Piggy could not find out whether this was published. {}",
                            failure.message
                        ));
                    }
                },
            )?;
        }
        match &statuses {
            Ok(_) => Ok(()),
            Err(failure) => note_failure(conn, service, &login, failure),
        }
    })
    .await?;
    Ok(result)
}

/// Looks for a post that may have arrived although the service did not say so.
async fn find(
    app: &App,
    client: &Client<'_>,
    login: &Login,
    id: Id,
    delivery: Delivery,
    channel: &Stored,
) -> anyhow::Result<Result<(), Failure>> {
    let service = channel.outlet();
    let mut attempt = delivery.attempt();
    let earlier = delivery.doubt.as_ref().map(|doubt| &doubt.content);
    let look = look(client, channel, &delivery, &mut attempt, earlier).await;
    let result = look.as_ref().map(drop).map_err(Clone::clone);
    let login = login.clone();
    app.write(move |conn| {
        let found = look.as_ref().ok().map(|(look, _)| look);
        let interference = interference(conn, id, service, &attempt, found)?;
        let is_busy = interference.is_some();
        let look = match interference {
            Some(failure) => look.and(Err(failure)),
            None => look,
        };
        let claimed = delivery::claimed(conn, id)?;
        let has_twin = delivery::has_twin(conn, id, &attempt)?;
        change(
            conn,
            id,
            delivery.request,
            delivery.state,
            |delivery| match &look {
                // During the look, a browser brought back that all of the thread is out.
                _ if !delivery.parts.is_empty()
                    && delivery.parts.len() >= delivery.content.segments.len() => {}
                Ok((look, gone)) => {
                    if let Some(draft) = gone {
                        delivery.lost_draft(draft);
                    }
                    let is_earlier = matches!(look, Look::Rival(_));
                    if is_earlier {
                        delivery.is_earlier_attempt();
                    }
                    let (parts, verdict) =
                        look.judge(&attempt, &delivery.parts, &claimed, has_twin);
                    if delivery.was_found(&parts, &verdict, service) {
                        if is_earlier {
                            delivery.had_arrived(service);
                        }
                        return;
                    }
                    match verdict {
                        Verdict::Found(remote_id) => delivery.arrived(&remote_id),
                        Verdict::NotThere => {
                            let reason = format!(
                                "The post is not {}, so it was not published. \
                                 You can publish it again.",
                                service.place()
                            );
                            delivery.is_gone(&reason, None);
                            if delivery.has_rival(service) {
                                delivery.doubt = None;
                            }
                            // An older attempt was not looked for.
                            delivery.may_turn_up(attempt.clone());
                        }
                        Verdict::Unsure(reason) => {
                            // Another look would find the same again.
                            delivery.doubt.take_if(|doubt| *doubt == attempt);
                            delivery.is_unclear(&format!("{service} {reason}"), service);
                        }
                        Verdict::Other(url) => delivery.is_another(url, service),
                    }
                }
                // This was not one of the few looks at the rest of a thread.
                Err(failure) if is_busy => {
                    if delivery.state == State::Unknown {
                        delivery.could_not_look(service, failure);
                    }
                    delivery.check_at = Some(unix_now() + BUSY).max(failure.retry_at());
                }
                Err(failure) if delivery.state == State::Published => {
                    delivery.may_be_unfinished(failure, unix_now());
                }
                Err(failure) => delivery.could_not_look(service, failure),
            },
        )?;
        match &look {
            Ok(_) => Ok(()),
            Err(failure) => note_failure(conn, service, &login, failure),
        }
    })
    .await?;
    Ok(result)
}
