//! Manual channels: networks where the user publishes by hand. Piggy gets the post ready, and tells them when it is time.
//!
//! They need no login, and Piggy never talks to the network. In the catalog, they are direct ones with reminders.

use std::sync::Arc;

use axum::{
    Json,
    extract::{
        Path, State,
        rejection::{JsonRejection, PathRejection},
    },
    http::StatusCode,
};
use piggy_rules::{Rules, Service};
use serde::{Deserialize, Serialize};
use serde_json::Map;

use crate::{
    channel::{self, Channel, Reminders, Stored},
    http::{ApiError, App},
    id::Id,
};

/// In characters.
const MAX_NAME: usize = 100;

#[derive(Deserialize)]
pub struct Form {
    /// The name of the network in the catalog.
    network: String,
    /// Only the user sees it. It tells two channels of a network apart.
    name: String,
}

#[derive(Serialize)]
pub struct Added {
    channel: Id,
}

/// `POST /api/channels`: adds a manual channel. One with the same name stays the same channel, also after it was removed.
pub async fn add(
    State(app): State<Arc<App>>,
    form: Result<Json<Form>, JsonRejection>,
) -> Result<Json<Added>, ApiError> {
    let Json(Form { network, name }) = form?;
    let refused = |message| ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, message);
    let rules = piggy_rules::find(Service::Direct, &network).filter(|rules| rules.is_manual());
    let Some(Rules { platform, .. }) = rules else {
        return Err(refused("Piggy does not know this network."));
    };
    let name = name.trim();
    if name.is_empty() {
        return Err(refused("Enter a name."));
    }
    if name.chars().count() > MAX_NAME {
        return Err(refused("This name is too long."));
    }
    let stored = Stored {
        remote_id: format!("manual {} {}", platform.id, name.to_lowercase()),
        organization: None,
        channel: Channel {
            service: Service::Direct,
            platform: platform.id.into(),
            name: name.into(),
            handle: None,
            kind: None,
            state: channel::State::Ready,
            note: None,
            text_limit: None,
            reminders: Reminders::Always,
            default_reminder: true,
            slots: None,
            boards: None,
            schema: None,
            tools: Vec::new(),
            defaults: Map::new(),
        },
    };
    let channel = stored.id();
    app.write(move |conn| channel::store(conn, stored)).await?;
    // After a backup was restored, browsers can have brought back posts for it.
    app.publisher.wake();
    Ok(Json(Added { channel }))
}

/// `DELETE /api/channels/{channel id}`: only for manual ones. The others belong to a service or an account.
pub async fn remove(
    State(app): State<Arc<App>>,
    id: Result<Path<Id>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    let Path(id) = id?;
    let is_manual = app
        .write(move |conn| {
            let stored = channel::read(conn, id)?;
            let is_manual = stored.is_some_and(|stored| stored.channel.is_manual());
            if is_manual {
                channel::update(conn, id, |channel| channel.state = channel::State::Gone)?;
            }
            Ok(is_manual)
        })
        .await?;
    if !is_manual {
        let message = "There is no such manual channel.";
        return Err(ApiError::new(StatusCode::NOT_FOUND, message));
    }
    Ok(StatusCode::NO_CONTENT)
}
