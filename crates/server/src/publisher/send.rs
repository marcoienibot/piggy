//! Sends pending deliveries.

use std::{collections::HashMap, time::Duration};

use rusqlite::{Connection, OptionalExtension};
use tokio::time::{sleep, timeout};

use super::{interference, look, note_failure, search::Verdict, store};
use crate::{
    channel::{self, Stored},
    connection,
    db::Json,
    delivery::{self, Delivery, MAX_AGE, OVERDUE, State, change},
    http::App,
    id::Id,
    media,
    services::{
        Cause, Client, Created, Failure, File, Login, Look, MayGo, Media, Outlet, RemoteFile,
        Segment, Submission, Written,
    },
    time::unix_now,
};

/// Buffer deletes files after 7 days if no post has them. In seconds.
const REUSE_FILES: i64 = 6 * 24 * 60 * 60;

/// How much later than without an upload a post of a direct account can go out, in seconds. Nobody wants it after
/// that, for example because the computer slept in the meantime.
const LONGEST_UPLOAD: i64 = OVERDUE - MAX_AGE;

/// A thread does not wait longer than this until a network takes its next post.
const PATIENCE: Duration = Duration::from_secs(60);

/// When nobody wants a post any more that goes out now, whatever took so long.
fn until(delivery: &Delivery) -> i64 {
    delivery.due_at.unwrap_or(delivery.requested_at) + OVERDUE
}

/// Sends a post to the channels of a service that are waiting for it, one after the other.
pub async fn send(app: &App, post: Id, service: Outlet) -> anyhow::Result<()> {
    loop {
        let next = move |conn: &mut Connection| {
            let now = unix_now();
            let mut pending = delivery::of_outlet(conn, State::Pending, service)?;
            pending.retain(|(_, delivery, _)| {
                delivery.post == post && delivery.check_at.is_none_or(|at| at <= now)
            });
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
        if service.is_manual() && problem.is_none() {
            ask_user(app, id, &delivery).await?;
            continue;
        }
        let Some(login) = login.filter(|_| problem.is_none()) else {
            let problem =
                problem.unwrap_or_else(|| format!("{service} is not connected any more."));
            let failure = Failure::refused(problem);
            fail(app, id, delivery.request, service, None, failure, false).await?;
            continue;
        };
        let client = app.services.client(login.clone());
        // Nothing is lost if this stops here. The post is still pending after the next start.
        let segments = tokio::select! {
            segments = prepare(app, &client, &login, id, &delivery, &channel) => segments?,
            () = app.publisher.stopped() => return Ok(()),
        };
        let Some(segments) = segments else { continue };
        let mut submission = Submission {
            post,
            key: delivery.key(),
            version: delivery.content.version(),
            channel,
            segments,
            settings: delivery.content.settings.clone(),
            reminder: delivery.reminder,
            due_at: delivery.due_at,
            until: until(&delivery),
            parts: Vec::new(),
            draft: None,
        };
        if client.has_drafts() {
            let has_draft = tokio::select! {
                has_draft = write_draft(app, &client, &login, id, &delivery, &mut submission) => has_draft?,
                () = app.publisher.stopped() => return Ok(()),
            };
            if !has_draft {
                continue;
            }
        }
        if !claim(app, id, &delivery, service, login.clone()).await? {
            continue;
        }
        // How long the next post of a thread has waited because the network asked for it.
        let mut waited = Duration::ZERO;
        // A network can get the posts of a thread one by one.
        loop {
            if !submission.parts.is_empty() {
                sleep(client.pause()).await;
            }
            // The user can have removed the account in the meantime.
            let may_go = async {
                let (channel, used) = (delivery.channel, login.clone());
                let look = move |conn: &Connection| obstacle(conn, channel, service, &used);
                let reason = store(app, look).await;
                reason.map_or(Ok(()), |reason| Err(Failure::refused(reason)))
            };
            let mut result = client.create(&submission, may_go).await;
            let limit = result.as_ref().err().and_then(Failure::retry_at);
            if let Some(until) = limit.filter(|_| !submission.parts.is_empty()) {
                // Nobody would send the rest of a thread later.
                let wait = Duration::from_secs((until - unix_now()).max(1) as u64);
                waited += wait;
                if waited <= PATIENCE {
                    tokio::select! {
                        () = sleep(wait) => continue,
                        // Nothing is on its way, so nobody has to look for this post later.
                        () = app.publisher.stopped() => {
                            let reason = format!("Piggy was stopped while {service} let it wait.");
                            result = Err(Failure::refused(reason));
                        }
                    }
                }
            }
            let mut forget = None;
            match &result {
                Ok(Created::Out(parts, _)) => {
                    let ids = parts.iter().map(|part| part.id.clone());
                    submission.parts.extend(ids);
                    waited = Duration::ZERO;
                }
                Ok(Created::Moved(to)) => submission.channel.organization = Some(to.clone()),
                Err(failure) if failure.cause == Cause::Refused && !service.is_direct() => {
                    // This service may have lost its copy. A retry uploads it again.
                    forget = client.file_owner(&submission.channel, submission.key);
                }
                _ => {}
            }
            if !settle(app, id, &delivery, service, login.clone(), forget, result).await {
                break;
            }
        }
    }
}

/// On a manual channel, a post that is due waits for the user, who publishes it and says so.
async fn ask_user(app: &App, id: Id, delivery: &Delivery) -> anyhow::Result<()> {
    let Delivery {
        request, channel, ..
    } = *delivery;
    let settings = delivery.content.settings.clone();
    app.write(move |conn| {
        change(conn, id, request, State::Pending, |delivery| {
            delivery.state = State::Unknown;
            delivery.check_at = None;
        })?;
        channel::update(conn, channel, |channel| channel.defaults = settings)
    })
    .await
}

/// Gives up a delivery that was not sent, or lets it wait for the next try. That says nothing about an earlier
/// attempt, except if Piggy `has_looked` for that one. `login` is the one that was used, if there was one.
async fn fail(
    app: &App,
    id: Id,
    request: Id,
    service: Outlet,
    login: Option<&Login>,
    failure: Failure,
    has_looked: bool,
) -> anyhow::Result<()> {
    if failure.cause == Cause::Unwanted {
        // The next round finds out whether it can still go out, for example with the new login.
        return Ok(());
    }
    let pause = app.services.retry_delay();
    let login = login.cloned();
    app.write(move |conn| {
        change(conn, id, request, State::Pending, |delivery| {
            if delivery.tries_again(service, &failure, pause) {
                return;
            }
            let is_known = has_looked && delivery.has_rival(service);
            if !is_known && delivery.is_in_doubt() && delivery.is_earlier_attempt() {
                delivery.could_not_look(service, &failure);
            } else {
                delivery.is_gone(&failure.message, failure.retry_at());
            }
        })?;
        match &login {
            Some(login) => note_failure(conn, service, login, &failure),
            None => Ok(()),
        }
    })
    .await
}

/// Does everything that comes before the post itself. Returns its texts with the uploaded files, or `None`
/// if it should not be sent any more.
async fn prepare(
    app: &App,
    client: &Client<'_>,
    login: &Login,
    id: Id,
    delivery: &Delivery,
    channel: &Stored,
) -> anyhow::Result<Option<Vec<Segment>>> {
    let service = channel.outlet();
    let is_done = is_done(app, client, id, delivery, channel).await?;
    let has_looked = is_done.is_ok();
    let result = match is_done {
        Ok(true) => return Ok(None),
        Ok(false) => match delivery.is_late(service, unix_now()) {
            Some(reason) => Err(Failure::refused(reason)),
            None => {
                let may_go: &MayGo = &|| Box::pin(may_change(app, id, delivery, service, login));
                upload_in_time(app, client, channel, delivery, may_go).await?
            }
        },
        Err(failure) => Err(failure),
    };
    let result = match result {
        Ok(segments) => client
            .check(channel, &segments)
            .await
            .map(|moved| (segments, moved)),
        Err(failure) => Err(failure),
    };
    match result {
        Ok((segments, None)) => return Ok(Some(segments)),
        // It starts again with the new id.
        Ok((_, Some(to))) => {
            let channel = delivery.channel;
            app.write(move |conn| channel::has_moved(conn, channel, &to))
                .await?;
        }
        Err(failure) => {
            let request = delivery.request;
            fail(app, id, request, service, Some(login), failure, has_looked).await?;
        }
    }
    Ok(None)
}

/// Makes the draft that becomes the post. Returns `false` if the post should not be sent any more.
async fn write_draft(
    app: &App,
    client: &Client<'_>,
    login: &Login,
    id: Id,
    delivery: &Delivery,
    submission: &mut Submission,
) -> anyhow::Result<bool> {
    let (service, request) = (submission.channel.outlet(), delivery.request);
    let key = delivery.key();
    let of_doubt = || delivery.doubt.as_ref()?.draft.as_ref();
    let known = delivery.draft.as_ref().or_else(of_doubt);
    submission.draft = known.map(|draft| draft.id.clone());
    let may_go: &MayGo = &|| Box::pin(may_change(app, id, delivery, service, login));
    let failure = match client.draft(submission, may_go).await {
        Ok(Some(Written { draft, problem })) => {
            submission.draft = Some(draft.id.clone());
            // Before anybody can see it, so that Piggy always finds it again.
            app.write(move |conn| delivery::has_draft(conn, id, key, &draft))
                .await?;
            problem
        }
        Ok(None) => None,
        Err(failure) => Some(failure),
    };
    let Some(failure) = failure else {
        return Ok(true);
    };
    fail(app, id, request, service, Some(login), failure, true).await?;
    Ok(false)
}

/// Fails if the post does not wait to be sent with this login any more. The user can take it back at any time.
async fn may_change(
    app: &App,
    id: Id,
    delivery: &Delivery,
    service: Outlet,
    login: &Login,
) -> Result<(), Failure> {
    let Delivery {
        request, channel, ..
    } = *delivery;
    let login = login.clone();
    let reason = store(app, move |conn| {
        let now = delivery::read(conn, id)?;
        let waits = |now: Delivery| now.request == request && now.state == State::Pending;
        if !now.is_some_and(waits) {
            return Ok(Some("The post was taken back.".into()));
        }
        obstacle(conn, channel, service, &login)
    });
    let reason: Option<String> = reason.await;
    reason.map_or(Ok(()), |reason| Err(Failure::unwanted(reason)))
}

/// Looks for an earlier attempt that had no clear answer. If it is or could be at the service, the delivery
/// is about that one again. Returns whether there is nothing to send now, also because it is not due yet.
///
/// A draft of an earlier try can be online too, for example because the user published it there.
async fn is_done(
    app: &App,
    client: &Client<'_>,
    id: Id,
    delivery: &Delivery,
    channel: &Stored,
) -> anyhow::Result<Result<bool, Failure>> {
    let of_draft = || delivery.draft.is_some().then(|| delivery.attempt());
    let doubt = delivery.doubt.clone();
    let Some(mut attempt) = doubt.clone().or_else(of_draft) else {
        return Ok(Ok(false));
    };
    let (service, request) = (channel.outlet(), delivery.request);
    let content = Some(&delivery.content);
    let (look, gone) = match look(client, channel, delivery, &mut attempt, content).await {
        Ok(found) => found,
        Err(failure) => return Ok(Err(failure)),
    };
    app.write(move |conn| {
        if let Some(failure) = interference(conn, id, service, &attempt, Some(&look))? {
            return Ok(Err(failure));
        }
        let has_twin = delivery::has_twin(conn, id, &attempt)?;
        let (parts, verdict) = look.judge(&attempt, &[], &delivery::claimed(conn, id)?, has_twin);
        let is_out = !parts.is_empty();
        let mut is_done = is_out || verdict != Verdict::NotThere;
        let looked_for = attempt.draft.as_ref().map(|draft| draft.id.clone());
        let is_pending = change(conn, id, request, State::Pending, |delivery| {
            // During the look, a browser can have brought back another attempt. This look says nothing about that one.
            let newer = delivery.doubt.take_if(|now| Some(&*now) != doubt.as_ref());
            if let Some(draft) = &gone {
                delivery.lost_draft(draft);
            }
            if is_done {
                delivery.doubt = Some(attempt);
            }
            if is_out {
                if matches!(look, Look::Rival(_)) {
                    delivery.doubt = None;
                } else {
                    delivery.is_earlier_attempt();
                }
                delivery.was_found(&parts, &verdict, service);
                delivery.had_arrived(service);
                return;
            }
            match &verdict {
                Verdict::NotThere => {
                    let waits = newer.is_none() && delivery.waits(service, unix_now());
                    if !delivery.has_rival(service) {
                        delivery.doubt.take_if(|_| !waits);
                        if let Some(doubt) = &mut delivery.doubt {
                            doubt.was_looked_for = true;
                        }
                    }
                    // Then Piggy looks for that one, too.
                    let draft = delivery.draft.as_ref().map(|draft| &draft.id);
                    let has_another = draft.is_some() && draft != looked_for.as_ref();
                    is_done = has_another || waits;
                    // The delivery is not what it was when this began.
                    is_done |= gone.is_some() || newer.is_some();
                }
                Verdict::Found(remote_id) => {
                    delivery.is_earlier_attempt();
                    delivery.arrived(remote_id);
                    delivery.had_arrived(service);
                }
                Verdict::Unsure(reason) => {
                    delivery.is_earlier_attempt();
                    delivery.is_unclear(&format!("{service} {reason}"), service);
                }
                Verdict::Other(url) => {
                    delivery.is_earlier_attempt();
                    delivery.is_another(url.clone(), service);
                }
            }
            if newer.is_some() {
                delivery.doubt = newer;
            }
        })?;
        // The user can have taken it back during the look.
        Ok(Ok(is_done || !is_pending))
    })
    .await
}

/// Uploads the files of a post as long as somebody wants it. A service can use them for the next try, so there it goes on.
async fn upload_in_time(
    app: &App,
    client: &Client<'_>,
    channel: &Stored,
    delivery: &Delivery,
    may_go: &MayGo<'_>,
) -> anyhow::Result<Result<Vec<Segment>, Failure>> {
    let service = channel.outlet();
    let upload = upload(app, client, channel, delivery, may_go);
    if !service.is_direct() {
        return upload.await;
    }
    let end = until(delivery);
    let left = Duration::from_secs((end - unix_now()).max(0) as u64);
    let too_late = || Failure::refused(delivery.is_late(service, end).unwrap_or_default());
    let result = timeout(left, upload).await;
    result.unwrap_or_else(|_| Ok(Err(too_late())))
}

/// Uploads the images and videos, except the ones that the service has already.
async fn upload(
    app: &App,
    client: &Client<'_>,
    channel: &Stored,
    delivery: &Delivery,
    may_go: &MayGo<'_>,
) -> anyhow::Result<Result<Vec<Segment>, Failure>> {
    let segments = &delivery.content.segments;
    let owner = client.file_owner(channel, delivery.key());
    let mut known = HashMap::new();
    if let Some(owner) = owner.clone() {
        let media = segments.iter().flat_map(|segment| &segment.media);
        let ids: Vec<Id> = media.map(|media| media.id).collect();
        let read = move |conn: &mut Connection| remote_files(conn, &ids, &owner);
        known = app.db.call(read).await?;
        if let Err(failure) = client.keep_present(&mut known).await {
            return Ok(Err(failure));
        }
    }
    let mut uploaded = Vec::new();
    for segment in segments {
        let mut files = Vec::new();
        for delivery::Media { id, alt_text } in &segment.media {
            let id = *id;
            let media = app.db.call(move |conn| media::read(conn, id)).await?;
            let Some(media) = media else {
                return Ok(Err(Failure::refused(
                    "An image or video of this post is no longer on the server.",
                )));
            };
            let is_video = media.is_video();
            let local = File {
                path: app.media.file(id),
                name: format!("{id}.{}", media::extension(&media.mime)),
                size: media.size as u64,
                mime: media.mime,
                alt_text: alt_text.clone(),
            };
            let remote = match known.get(&id).cloned() {
                Some(remote) => remote,
                None => match upload_file(app, client, owner.clone(), id, &local, may_go).await? {
                    Ok(remote) => remote,
                    Err(failure) => return Ok(Err(failure)),
                },
            };
            if owner.is_some() {
                known.insert(id, remote.clone());
            }
            files.push(Media {
                file: remote,
                local,
                is_video,
                alt_text: alt_text.clone(),
            });
        }
        uploaded.push(Segment {
            text: segment.text.clone(),
            media: files,
        });
    }
    Ok(Ok(uploaded))
}

async fn upload_file(
    app: &App,
    client: &Client<'_>,
    owner: Option<String>,
    id: Id,
    file: &File,
    may_go: &MayGo<'_>,
) -> anyhow::Result<Result<RemoteFile, Failure>> {
    let remote = match client
        .upload(owner.as_deref().unwrap_or_default(), file, may_go)
        .await
    {
        Ok(remote) => remote,
        Err(failure) => return Ok(Err(failure)),
    };
    let Some(owner) = owner else {
        return Ok(Ok(remote));
    };
    let stored = Json(remote.clone());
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

/// Those of the files that were uploaded already.
fn remote_files(
    conn: &Connection,
    ids: &[Id],
    owner: &str,
) -> rusqlite::Result<HashMap<Id, RemoteFile>> {
    let mut query = conn.prepare(
        "SELECT file FROM remote_media WHERE media_id = ?1 AND account = ?2 AND uploaded_at > ?3",
    )?;
    let mut files = HashMap::new();
    for id in ids {
        let file = query.query_row((id, owner, unix_now() - REUSE_FILES), |row| {
            Ok(row.get::<_, Json<_>>(0)?.0)
        });
        files.extend(file.optional()?.map(|file| (*id, file)));
    }
    Ok(files)
}

/// Why nothing can be published with this login any more, if that is so.
fn obstacle(
    conn: &Connection,
    channel: Id,
    service: Outlet,
    login: &Login,
) -> rusqlite::Result<Option<String>> {
    let gone = || format!("{service} is not connected any more.");
    let channel = channel::read(conn, channel)?;
    let problem = channel.map_or_else(|| Some(gone()), |stored| stored.channel.not_ready());
    Ok(match connection::login(conn, service)? {
        _ if problem.is_some() => problem,
        Some(now) if now == *login => None,
        Some(_) => Some(format!("{service} was connected again in the meantime.")),
        None => Some(gone()),
    })
}

/// Notes that the post is about to be sent with this login. After this, only an answer of the service says
/// what became of it. Returns `false` if it should not be sent, because something changed during the upload.
async fn claim(
    app: &App,
    id: Id,
    delivery: &Delivery,
    service: Outlet,
    login: Login,
) -> anyhow::Result<bool> {
    if app.publisher.is_stopping() {
        return Ok(false);
    }
    let Delivery {
        request, channel, ..
    } = *delivery;
    app.write(move |conn| {
        if obstacle(conn, channel, service, &login)?.is_some() {
            return Ok(false);
        }
        let now = unix_now();
        let mut is_claimed = false;
        change(conn, id, request, State::Pending, |delivery| {
            // A browser brought back what a restored backup had lost. Piggy has to look for that first.
            if delivery.doubt.is_some() && !delivery.has_rival(service) {
                return;
            }
            // The clock of the computer can go back.
            if delivery.waits(service, now) {
                return;
            }
            // The services refuse a post whose time has passed.
            let started_at = match service {
                Outlet::Service(_) => now,
                Outlet::Direct { .. } => now - LONGEST_UPLOAD,
            };
            if let Some(reason) = delivery.is_late(service, started_at) {
                delivery.is_gone(reason, None);
                return;
            }
            delivery.state = State::Submitting;
            delivery.submitted_at = Some(now);
            delivery.check_at = None;
            delivery.error = None;
            is_claimed = true;
        })?;
        Ok(is_claimed)
    })
    .await
}

/// Stores the answer to the request that creates a post. Returns whether the next post of a thread can follow.
async fn settle(
    app: &App,
    id: Id,
    delivery: &Delivery,
    service: Outlet,
    login: Login,
    forget_files_of: Option<String>,
    result: Result<Created, Failure>,
) -> bool {
    let (lookup_delay, pause) = (app.services.lookup_delay(), app.services.retry_delay());
    let Delivery {
        request, channel, ..
    } = *delivery;
    store(app, move |conn| {
        let now = unix_now();
        let mut goes_on = false;
        let mut sent = None;
        change(conn, id, request, State::Submitting, |delivery| {
            match &result {
                Ok(Created::Out(parts, _)) => {
                    for part in parts {
                        delivery.is_out(part, service);
                    }
                    goes_on = delivery.state == State::Submitting;
                }
                Ok(Created::Moved(_)) => goes_on = true,
                Ok(Created::Held(remote_id)) => {
                    delivery.arrived(remote_id);
                    if delivery.canceling && delivery.goes_out_now(now) {
                        delivery.is_too_late(service);
                    }
                }
                Err(failure) if failure.cause == Cause::Unclear && !service.can_look() => {
                    delivery.may_have_arrived(&failure.message, service);
                }
                Err(failure) if !delivery.parts.is_empty() => {
                    let may_be_out = failure.cause == Cause::Unclear;
                    let mut reason = failure.message.clone();
                    if may_be_out {
                        reason += " The next post may have arrived anyway, so Piggy is going to look for it.";
                    }
                    let look_at = may_be_out.then_some(now + lookup_delay);
                    delivery.has_stopped(&reason, may_be_out, look_at);
                }
                Err(failure) if failure.cause == Cause::Unclear => {
                    delivery.state = State::Unknown;
                    delivery.url.clone_from(&failure.other);
                    delivery.check_at = Some(now + lookup_delay);
                    delivery.error = Some(format!(
                        "{} The post may have arrived anyway, so Piggy is going to look for it.",
                        failure.message
                    ));
                }
                Err(failure) => {
                    if !delivery.tries_again(service, failure, pause) {
                        delivery.is_gone(&failure.message, failure.retry_at());
                    }
                }
            }
            sent = Some(delivery.content.clone());
        })?;
        let Some(content) = sent else {
            return Ok(false);
        };
        match &result {
            Ok(Created::Moved(to)) => channel::has_moved(conn, channel, to)?,
            Ok(created) => channel::update(conn, channel, |channel| {
                channel.defaults = content.settings;
                if let Created::Out(_, Some(names)) = created {
                    channel.name.clone_from(&names.name);
                    channel.handle.clone_from(&names.handle);
                }
            })?,
            Err(failure) => {
                if let Some(owner) = &forget_files_of {
                    for media in content.segments.iter().flat_map(|segment| &segment.media) {
                        conn.execute(
                            "DELETE FROM remote_media WHERE media_id = ?1 AND account = ?2",
                            (media.id, owner),
                        )?;
                    }
                }
                note_failure(conn, service, &login, failure)?;
            }
        }
        Ok(goes_on)
    })
    .await
}
