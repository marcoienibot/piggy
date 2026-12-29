//! Sends pending deliveries.

use piggy_rules::Service;
use rusqlite::{Connection, OptionalExtension};

use super::{
    note_failure,
    search::{Verdict, judge},
    store,
};
use crate::{
    channel::{self, Stored},
    connection,
    db::Json,
    delivery::{self, Content, Delivery, State, change},
    http::App,
    id::Id,
    media,
    services::{Cause, Client, Failure, File, Login, Media, RemoteFile, Segment, Submission},
    time::unix_now,
};

/// Buffer deletes files after 7 days if no post has them. In seconds.
const REUSE_FILES: i64 = 6 * 24 * 60 * 60;

/// Sends a post to the channels of a service that are waiting for it, one after the other.
pub async fn send(app: &App, post: Id, service: Service) -> anyhow::Result<()> {
    loop {
        let next = move |conn: &mut Connection| {
            let mut pending = delivery::of_service(conn, State::Pending, service)?;
            pending.retain(|(_, delivery, _)| delivery.post == post);
            Ok((
                pending.into_iter().next(),
                connection::login(conn, service)?,
            ))
        };
        let (Some((id, delivery, channel)), login) = app.db.call(next).await? else {
            return Ok(());
        };
        // Another account can be connected by now.
        let problem = channel.channel.not_ready();
        let Some(login) = login.filter(|_| problem.is_none()) else {
            let problem =
                problem.unwrap_or_else(|| format!("{service:?} is not connected any more."));
            fail(
                app,
                id,
                delivery.request,
                service,
                Failure::refused(problem),
            )
            .await?;
            continue;
        };
        let client = app.services.client(login.clone());
        // Nothing is lost if this stops here. The post is still pending after the next start.
        let segments = tokio::select! {
            segments = prepare(app, &client, id, &delivery, &channel) => segments?,
            () = app.publisher.stopped() => return Ok(()),
        };
        let Some(segments) = segments else { continue };
        let submission = Submission {
            channel,
            segments,
            settings: delivery.content.settings.clone(),
            reminder: delivery.reminder,
            due_at: delivery.due_at,
        };
        if claim(app, id, &delivery, login).await? {
            let result = client.create(&submission).await;
            settle(app, id, delivery.request, service, result).await;
        }
    }
}

/// Gives up a delivery that was not sent. That says nothing about an earlier attempt.
async fn fail(
    app: &App,
    id: Id,
    request: Id,
    service: Service,
    failure: Failure,
) -> anyhow::Result<()> {
    app.write(move |conn| {
        change(conn, id, request, State::Pending, |delivery| {
            if delivery.is_earlier_attempt() {
                delivery.could_not_look(service, &failure);
            } else {
                delivery.is_gone(&failure.message, failure.retry_at());
            }
        })?;
        note_failure(conn, service, &failure)
    })
    .await
}

/// Does everything that comes before the post itself. Returns its texts with the uploaded files, or `None`
/// if it should not be sent any more.
async fn prepare(
    app: &App,
    client: &Client<'_>,
    id: Id,
    delivery: &Delivery,
    channel: &Stored,
) -> anyhow::Result<Option<Vec<Segment>>> {
    let service = channel.channel.service;
    match is_there(app, client, id, delivery, channel).await? {
        Ok(false) => {}
        Ok(true) => return Ok(None),
        Err(failure) => {
            fail(app, id, delivery.request, service, failure).await?;
            return Ok(None);
        }
    }
    match upload(app, client, channel, &delivery.content).await? {
        Ok(segments) => Ok(Some(segments)),
        Err(failure) => {
            fail(app, id, delivery.request, service, failure).await?;
            Ok(None)
        }
    }
}

/// Looks for an earlier attempt that had no clear answer. If it is or could be at the service, the delivery
/// is about that one again.
async fn is_there(
    app: &App,
    client: &Client<'_>,
    id: Id,
    delivery: &Delivery,
    channel: &Stored,
) -> anyhow::Result<Result<bool, Failure>> {
    let Some(attempt) = delivery.doubt.clone() else {
        return Ok(Ok(false));
    };
    let (service, request) = (channel.channel.service, delivery.request);
    let found = match client.candidates(channel, &attempt).await {
        Ok(found) => found,
        Err(failure) => return Ok(Err(failure)),
    };
    let is_there = app
        .write(move |conn| {
            let verdict = judge(&attempt, &found, &delivery::claimed(conn, id)?);
            change(conn, id, request, State::Pending, |delivery| {
                match &verdict {
                    Verdict::NotThere => delivery.doubt = None,
                    Verdict::Found(remote_id) => {
                        delivery.is_earlier_attempt();
                        delivery.arrived(remote_id);
                        delivery.error = Some(format!(
                            "The post had arrived at {service:?} the first time, so it was not sent again."
                        ));
                    }
                    Verdict::Unsure(reason) => {
                        delivery.is_earlier_attempt();
                        delivery.is_unclear(&format!("{service:?} {reason}"), service);
                    }
                }
            })?;
            Ok(verdict != Verdict::NotThere)
        })
        .await?;
    Ok(Ok(is_there))
}

/// Uploads the images and videos, except the ones that the service has already.
async fn upload(
    app: &App,
    client: &Client<'_>,
    channel: &Stored,
    content: &Content,
) -> anyhow::Result<Result<Vec<Segment>, Failure>> {
    let owner = client.file_owner(channel);
    let mut segments = Vec::new();
    for segment in &content.segments {
        let mut files = Vec::new();
        for delivery::Media { id, alt_text } in &segment.media {
            let (id, key) = (*id, owner.clone());
            let (remote, media) = app
                .db
                .call(move |conn| Ok((remote_file(conn, id, &key)?, media::read(conn, id)?)))
                .await?;
            let Some(media) = media else {
                return Ok(Err(Failure::refused(
                    "An image or video of this post is no longer on the server.",
                )));
            };
            let is_video = media.is_video();
            let remote = match remote {
                Some(remote) => remote,
                None => match upload_file(app, client, &owner, id, media).await? {
                    Ok(remote) => remote,
                    Err(failure) => return Ok(Err(failure)),
                },
            };
            files.push(Media {
                file: remote,
                is_video,
                alt_text: alt_text.clone(),
            });
        }
        segments.push(Segment {
            text: segment.text.clone(),
            media: files,
        });
    }
    Ok(Ok(segments))
}

async fn upload_file(
    app: &App,
    client: &Client<'_>,
    owner: &str,
    id: Id,
    media: media::Media,
) -> anyhow::Result<Result<RemoteFile, Failure>> {
    let file = File {
        path: app.media.file(id),
        name: format!("{id}.{}", media.extension()),
        size: media.size as u64,
        mime: media.mime,
    };
    let remote = match client.upload(owner, &file).await {
        Ok(remote) => remote,
        Err(failure) => return Ok(Err(failure)),
    };
    let (owner, stored) = (owner.to_owned(), Json(remote.clone()));
    app.write(move |conn| {
        conn.execute(
            "INSERT OR REPLACE INTO remote_media (media_id, account, file, uploaded_at)
             VALUES (?1, ?2, ?3, ?4)",
            (id, owner, stored, unix_now()),
        )?;
        Ok(())
    })
    .await?;
    Ok(Ok(remote))
}

fn remote_file(conn: &Connection, id: Id, owner: &str) -> rusqlite::Result<Option<RemoteFile>> {
    let sql =
        "SELECT file FROM remote_media WHERE media_id = ?1 AND account = ?2 AND uploaded_at > ?3";
    let file = conn.query_row(sql, (id, owner, unix_now() - REUSE_FILES), |row| {
        Ok(row.get::<_, Json<_>>(0)?.0)
    });
    file.optional()
}

/// Notes that the post is about to be sent with this login. After this, only an answer of the service says
/// what became of it. Returns `false` if it should not be sent, because something changed during the upload.
async fn claim(app: &App, id: Id, delivery: &Delivery, login: Login) -> anyhow::Result<bool> {
    if app.publisher.is_stopping() {
        return Ok(false);
    }
    let Delivery {
        request, channel, ..
    } = *delivery;
    app.write(move |conn| {
        let channel = channel::read(conn, channel)?;
        let is_ready = channel.is_some_and(|stored| stored.channel.not_ready().is_none());
        if !is_ready || connection::login(conn, login.service())? != Some(login) {
            return Ok(false);
        }
        let now = unix_now();
        let mut is_claimed = false;
        change(conn, id, request, State::Pending, |delivery| {
            // A browser brought back what a restored backup had lost. Piggy has to look for that first.
            if delivery.doubt.is_some() {
                return;
            }
            if let Some(reason) = delivery.is_late(now) {
                delivery.is_gone(reason, None);
                return;
            }
            delivery.state = State::Submitting;
            delivery.submitted_at = Some(now);
            is_claimed = true;
        })?;
        Ok(is_claimed)
    })
    .await
}

/// Stores the answer to the request that creates a post.
async fn settle(app: &App, id: Id, request: Id, service: Service, result: Result<String, Failure>) {
    let lookup_delay = app.services.lookup_delay();
    store(app, move |conn| {
        let now = unix_now();
        let mut sent = None;
        change(conn, id, request, State::Submitting, |delivery| {
            match &result {
                Ok(remote_id) => {
                    delivery.arrived(remote_id);
                    if delivery.canceling && delivery.goes_out_now(now) {
                        delivery.is_too_late(service);
                    }
                }
                Err(failure) if failure.cause == Cause::Unclear => {
                    delivery.state = State::Unknown;
                    delivery.check_at = Some(now + lookup_delay);
                    delivery.error = Some(format!(
                        "{} The post may have arrived anyway, so Piggy is going to look for it.",
                        failure.message
                    ));
                }
                Err(failure) => delivery.is_gone(&failure.message, failure.retry_at()),
            }
            sent = Some((delivery.channel, delivery.content.clone()));
        })?;
        let Some((channel, content)) = sent else {
            return Ok(());
        };
        match &result {
            Ok(_) => channel::update(conn, channel, |channel| channel.defaults = content.settings),
            Err(failure) => {
                if failure.cause == Cause::Refused {
                    // Maybe the service does not have a file any more. A retry uploads them again.
                    for media in content.segments.iter().flat_map(|segment| &segment.media) {
                        conn.execute("DELETE FROM remote_media WHERE media_id = ?1", [media.id])?;
                    }
                }
                note_failure(conn, service, failure)
            }
        }
    })
    .await;
}
