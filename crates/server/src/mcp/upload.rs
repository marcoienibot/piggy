//! How agents add images and videos to a draft: a tool gives them an address, and they send the file there.
//!
//! The file is usually on the computer of the agent. As text in a tool call, the model would have to write
//! every byte of it. And a server that fetches an address it is given can be made to look around in its own
//! network, so Piggy never fetches anything for an agent.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Json,
    body::Body,
    extract::{Path, State, rejection::PathRejection},
    http::{HeaderMap, StatusCode},
};
use rusqlite::Connection;
use serde::Serialize;

use super::draft::{self, Draft};
use crate::{
    auth::{hash_token, lock, new_token},
    http::{ApiError, App},
    id::Id,
    media, token,
};

const LIFETIME: Duration = Duration::from_secs(15 * 60);
/// For all agents together. The oldest one goes when there are more.
const MAX_TICKETS: usize = 100;

/// Allows one upload to a draft. The address is the only secret that it needs, so that the agent can hand
/// it to a program that does not know the token.
#[derive(Clone)]
pub struct Ticket {
    pub token: Id,
    pub draft: Id,
    pub posts: Vec<Id>,
    pub alt_text: Option<String>,
}

/// By the hash of the secret in the address. In memory, because they are gone after some minutes anyway.
pub type Tickets = HashMap<[u8; 32], (Ticket, Instant)>;

#[derive(Serialize)]
pub struct Upload {
    /// Works on the computer of the agent, if it has one.
    command: String,
    url: String,
    method: &'static str,
    expires_in_minutes: u64,
}

pub fn offer(app: &App, ticket: Ticket) -> anyhow::Result<Upload> {
    let secret = new_token()?;
    let now = Instant::now();
    let mut tickets = lock(&app.upload_tickets);
    tickets.retain(|_, (_, start)| now < *start + LIFETIME);
    if tickets.len() >= MAX_TICKETS {
        let oldest = tickets.iter().min_by_key(|(_, (_, start))| *start);
        let oldest = oldest.map(|(key, _)| *key);
        oldest.and_then(|key| tickets.remove(&key));
    }
    tickets.insert(hash_token(&secret), (ticket, now));
    let url = format!("{}/mcp/files/{secret}", app.public_url.origin());
    Ok(Upload {
        command: format!("curl --fail-with-body -T 'path/to/file' '{url}'"),
        url,
        method: "PUT",
        expires_in_minutes: LIFETIME.as_secs() / 60,
    })
}

/// `PUT /mcp/files/{secret}`: streams the body to a file and adds it to the draft. Works once.
pub async fn upload(
    State(app): State<Arc<App>>,
    secret: Result<Path<String>, PathRejection>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Draft>, ApiError> {
    let key = hash_token(&secret?.0);
    let now = Instant::now();
    let ticket = lock(&app.upload_tickets).remove(&key);
    let Some((ticket, _)) = ticket.filter(|(_, start)| now < *start + LIFETIME) else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "This address was used already, or it is too old. Read the draft to see if it has the file. If not, call attach_file again.",
        ));
    };
    // Before a large file arrives for nothing.
    let first = ticket.clone();
    app.write(move |conn| check(conn, &first))
        .await?
        .map_err(refused)?;
    let file = Id::new();
    media::add(app.clone(), file, &headers, body, ticket.alt_text.is_none()).await?;

    let address = app.public_url.origin().to_owned();
    let dir = app.media.clone();
    app.write(move |conn| match check(conn, &ticket)? {
        Ok((agent, posts)) => {
            let alt_text = ticket.alt_text.as_deref();
            draft::attach(conn, &address, &agent, ticket.draft, &posts, file, alt_text)
        }
        Err(reason) => {
            // Also before the AI gets to describe it.
            media::forget(conn, &dir, file)?;
            Ok(Err(reason))
        }
    })
    .await?
    .map(Json)
    .map_err(refused)
}

/// Returns the name of the agent, and the posts that get the file.
fn check(conn: &Connection, ticket: &Ticket) -> draft::Answer<(String, Vec<Id>)> {
    let Some(agent) = token::name(conn, ticket.token)? else {
        return Ok(Err("The user revoked the token of this agent.".into()));
    };
    let posts = draft::targets(conn, ticket.draft, Some(ticket.posts.clone()))?;
    Ok(posts.map(|posts| (agent, posts)))
}

fn refused(reason: String) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, reason)
}
