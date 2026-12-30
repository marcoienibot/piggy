//! Takes posts back from the services.

use std::slice::from_ref;

use rusqlite::Connection;

use super::{note_failure, store};
use crate::{
    channel, connection,
    delivery::{self, Delivery, State, change},
    http::App,
    services::{Cause, Client, Failure, Known, Outlet, Status},
    time::unix_now,
};

/// What came of taking a post back.
#[derive(Clone)]
enum Outcome {
    /// The service does not have it any more.
    Gone,
    /// The service says something else about it.
    Other(Status),
    TooLate,
    /// The service still has it.
    Failed(Failure),
    /// It was deleted, or not.
    Unclear(Failure),
}

pub async fn unschedule(app: &App, service: Outlet) -> anyhow::Result<()> {
    let read = move |conn: &mut Connection| {
        let mut deliveries = delivery::of_outlet(conn, State::Scheduled, service)?;
        deliveries.retain(|(_, delivery, _)| delivery.canceling);
        Ok((deliveries, connection::login(conn, service)?))
    };
    let (deliveries, login) = app.db.call(read).await?;
    let client = login.clone().map(|login| app.services.client(login));
    for (id, before, channel) in deliveries {
        // Another account does not have the posts of a channel that is gone.
        let client = client.as_ref();
        let client = client.filter(|_| channel.channel.state != channel::State::Gone);
        let outcome = match client {
            Some(client) => take_back(app, service, client, &before).await,
            None => Outcome::Failed(Failure::refused(format!(
                "Connect the channel again, or delete the post in {service}."
            ))),
        };
        let is_clear = !matches!(outcome, Outcome::Unclear(_));
        let pause = app.publisher.pause(service, is_clear);
        let login = login.clone();
        store(app, move |conn| {
            change(
                conn,
                id,
                before.request,
                State::Scheduled,
                |delivery| match &outcome {
                    Outcome::Gone => delivery.is_gone("", None),
                    Outcome::Other(status) => {
                        delivery.update(status, service, unix_now());
                        if delivery.canceling && delivery.state == State::Scheduled {
                            delivery.is_too_late(service);
                        }
                    }
                    Outcome::TooLate => delivery.is_too_late(service),
                    Outcome::Failed(failure) => {
                        delivery.canceling = false;
                        delivery.retry_at = failure.retry_at();
                        delivery.error = Some(format!(
                            "This is still scheduled, because it could not be taken back. {}",
                            failure.message
                        ));
                    }
                    Outcome::Unclear(failure) => delivery.may_be_gone(service, failure, pause),
                },
            )?;
            match (&outcome, &login) {
                (Outcome::Failed(failure) | Outcome::Unclear(failure), Some(login)) => {
                    note_failure(conn, service, login, failure)
                }
                _ => Ok(()),
            }
        })
        .await;
    }
    Ok(())
}

/// Deletes a post at the service. It asks for the state first, because deleting a post that is published
/// already would only hide that it is.
async fn take_back(
    app: &App,
    service: Outlet,
    client: &Client<'_>,
    delivery: &Delivery,
) -> Outcome {
    // The answers to deletions that say nothing. After two of them, one more look tells whether it is there.
    let mut unclear = Vec::new();
    loop {
        let status = match client.statuses(from_ref(&Known::from(delivery))).await {
            Ok(mut statuses) => {
                // Whatever kept it from answering before is over.
                app.publisher.pause(service, true);
                statuses.pop().unwrap_or(Status::Missing)
            }
            Err(failure) if unclear.is_empty() => return Outcome::Failed(failure),
            Err(failure) => return Outcome::Unclear(failure),
        };
        let now = unix_now();
        let mut delivery = delivery.clone();
        match status {
            Status::Missing if delivery.time() > now => return Outcome::Gone,
            // The user can have moved it there.
            Status::Waiting { due_at } if delivery.due_at.is_some() => {
                delivery.due_at = due_at.or(delivery.due_at);
            }
            Status::Waiting { .. } => {}
            status => return Outcome::Other(status),
        }
        if delivery.goes_out_now(now) {
            return Outcome::TooLate;
        }
        if unclear.len() == 2 {
            return Outcome::Failed(unclear.remove(0));
        }
        let id = delivery.remote_id.as_deref().unwrap_or_default();
        match client.delete(id).await {
            Ok(()) => return Outcome::Gone,
            Err(failure) if failure.cause == Cause::Unclear => unclear.push(failure),
            Err(failure) => return Outcome::Failed(failure),
        }
    }
}
