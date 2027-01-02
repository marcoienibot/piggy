use std::{
    collections::BTreeMap,
    io,
    path::Path,
    sync::{Arc, Mutex},
    time::Instant,
};

use axum::{
    Json, Router,
    extract::{
        DefaultBodyLimit, Request, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, delete, get, post, put},
};
use rusqlite::{Connection, ErrorCode};
use tokio::sync::{Notify, watch};
use tracing::error;

use crate::{
    account,
    ai::{self, Ai},
    auth::{self, RateLimit},
    config::PublicUrl,
    connection,
    db::{self, Db},
    manual, mcp,
    media::{self, MediaDir},
    notify,
    publisher::{self, Publisher},
    services::{self, Services},
    sync, token, web,
};

pub struct App {
    pub db: Db,
    pub started_at: Instant,
    pub public_url: PublicUrl,
    /// Needed to choose the password. Not stored: until then, every start makes a new one.
    pub setup_code: String,
    pub rate_limit: Mutex<RateLimit>,
    /// Tells which session changed the password last, by the hash of its token. All others end then.
    pub password_changes: watch::Sender<Option<[u8; 32]>>,
    pub agent_limits: Mutex<token::Limits>,
    /// Addresses at which agents can upload a file.
    pub upload_tickets: Mutex<mcp::Tickets>,
    pub media: MediaDir,
    pub ai: Ai,
    /// `None` after a start, so that the first browser that is up to date starts a cleanup.
    pub last_cleanup: Mutex<Option<Instant>>,
    /// Wakes the browsers. `None` when the server stops, which ends their event streams.
    pub latest_seq: watch::Sender<Option<i64>>,
    pub services: Services,
    pub publisher: Publisher,
    /// Something changed that the user may have to know. See [`notify::run`].
    pub news: Arc<Notify>,
}

impl App {
    /// Call this before serving, because it removes uploads that are not finished. Only what was on its way to
    /// a service may change here: browsers notice that a backup was restored by the latest seq.
    pub fn new(
        data_dir: &Path,
        public_url: PublicUrl,
        services: services::Options,
        ai: ai::Options,
    ) -> anyhow::Result<Arc<Self>> {
        let mut conn = db::open(data_dir)?;
        publisher::recover(&mut conn, services.lookup_delay)?;
        let media = MediaDir::open(data_dir)?;
        media.remove_unfinished()?;
        let latest_seq = sync::latest_seq(&conn)?;
        let db = Db::new(conn);
        Ok(Arc::new(Self {
            db: db.clone(),
            started_at: Instant::now(),
            public_url,
            setup_code: auth::new_setup_code()?,
            rate_limit: Mutex::default(),
            password_changes: watch::Sender::default(),
            agent_limits: Mutex::default(),
            upload_tickets: Mutex::default(),
            media,
            ai: Ai::new(ai),
            last_cleanup: Mutex::default(),
            latest_seq: watch::Sender::new(Some(latest_seq)),
            services: Services::new(services, db),
            publisher: Publisher::default(),
            news: Arc::default(),
        }))
    }

    /// Runs `work` in a transaction, and wakes the browsers if it touched synced rows. Everything that
    /// changes synced rows goes through this.
    pub async fn write<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let (latest_seq, news) = (self.latest_seq.clone(), self.news.clone());
        // All in one call, because a request whose client leaves is dropped, but not its blocking work.
        let work = move |conn: &mut Connection| {
            let transaction = conn.transaction()?;
            let result = work(&transaction)?;
            let seq = sync::latest_seq(&transaction)?;
            transaction.commit()?;
            let is_new = latest_seq.send_if_modified(|latest| match latest {
                Some(latest) if *latest < seq => {
                    *latest = seq;
                    true
                }
                _ => false,
            });
            if is_new {
                news.notify_one();
            }
            Ok(result)
        };
        self.db.call(work).await
    }

    /// Resolves when the server stops.
    pub async fn stopping(&self) {
        let mut latest_seq = self.latest_seq.subscribe();
        let _ = latest_seq.wait_for(Option::is_none).await;
    }
}

pub fn router(app: Arc<App>) -> Router {
    let logins = Router::new()
        .route("/connections", get(connection::list))
        .route(
            "/connections/{service}",
            put(connection::connect).delete(connection::disconnect),
        )
        .route("/connections/{service}/refresh", post(connection::refresh))
        .route("/accounts", get(account::list).post(account::connect))
        .route("/accounts/telegram/chats", post(account::find_chats))
        .route("/accounts/discord/channels", post(account::find_channels))
        .route(
            "/accounts/{id}",
            put(account::replace).delete(account::disconnect),
        )
        .route("/accounts/{id}/refresh", post(account::refresh))
        .route("/channels/{id}/lookup", post(connection::look_up))
        .route_layer(middleware::from_fn_with_state(app.clone(), hurry));
    let signed_in_only = Router::new()
        .merge(logins)
        .route(
            "/sync/push",
            post(sync::push).layer(DefaultBodyLimit::max(sync::MAX_PUSH)),
        )
        .route("/sync/pull", get(sync::pull))
        .route("/sync/events", get(sync::events))
        .route("/channels", post(manual::add))
        .route("/channels/{id}", delete(manual::remove))
        .route("/media/{id}", get(media::download).put(media::upload))
        .route("/deliveries/check", post(publisher::check_now))
        .route(
            "/notifications",
            get(notify::status)
                .put(notify::turn_on)
                .delete(notify::turn_off)
                .layer(DefaultBodyLimit::max(notify::MAX_SUBSCRIPTION)),
        )
        .route("/ai", get(ai::status))
        .route("/ai/edit", post(ai::edit))
        .route("/ai/alt-text", post(ai::alt_text::request))
        .route("/password", put(auth::change_password))
        .route("/tokens", get(token::list).post(token::create))
        .route("/tokens/{id}", delete(token::revoke))
        .route_layer(middleware::from_fn_with_state(
            app.clone(),
            auth::require_session,
        ));
    let api = Router::new()
        .merge(signed_in_only)
        .route("/setup", post(auth::set_up))
        .route(
            "/session",
            get(auth::session)
                .post(auth::sign_in)
                .delete(auth::sign_out),
        )
        .fallback(not_found);
    Router::new()
        .nest("/api", api)
        // `nest` leaves this one path to the web app.
        .route("/api/", any(not_found))
        // Agents look here for a way to sign in, and could not read the page of the web app.
        .route("/.well-known/{*path}", any(not_found))
        .fallback_service(get(web::serve))
        .layer(middleware::from_fn_with_state(app.clone(), check_origin))
        // It has its own rules about who can call it.
        .merge(mcp::router(app.clone()))
        // Changes nothing, and a share menu names no origin.
        .route("/share", get(web::serve).post(web::refuse_share))
        .layer(middleware::map_response(set_default_headers))
        .with_state(app)
}

async fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "Not found.")
}

/// See [`Services::hurry`].
async fn hurry(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    app.services.hurry(next.run(request)).await
}

/// Stops other sites from making the owner's browser change something here.
async fn check_origin(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let expected = app.public_url.origin();
    let origin = request.headers().get(header::ORIGIN);
    if request.method().is_safe() || origin.is_some_and(|origin| origin == expected) {
        return next.run(request).await;
    }
    ApiError::new(
        StatusCode::FORBIDDEN,
        format!(
            "Piggy does not accept changes from this address. Open it at {expected}. If that is the wrong address, set the right one (https, or http on localhost) with --public-url or PIGGY_PUBLIC_URL."
        ),
    )
    .into_response()
}

async fn set_default_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; img-src 'self' blob:; media-src 'self' blob:; base-uri 'none'; form-action 'self'; frame-ancestors 'none'; object-src 'none'",
        ),
    );
    // Another site that opens Piggy cannot use the same window again. Otherwise it could open `/share` there again and
    // again, and each time would start a draft.
    headers.insert(
        header::HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // Not `no-referrer`: with it, browsers send `Origin: null` for some writes.
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    response
}

/// An error that the web app can show as is.
pub struct ApiError {
    status: StatusCode,
    message: String,
    retry_after: Option<u64>,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            retry_after: None,
        }
    }

    pub fn into_message(self) -> String {
        self.message
    }

    pub fn too_many_attempts(retry_after: u64) -> Self {
        Self {
            retry_after: Some(retry_after),
            ..Self::new(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many attempts. Wait a minute, then try again.",
            )
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = Json(BTreeMap::from([("error", self.message)]));
        let mut response = (self.status, body).into_response();
        if let Some(seconds) = self.retry_after {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, seconds.into());
        }
        response
    }
}

impl From<JsonRejection> for ApiError {
    fn from(rejection: JsonRejection) -> Self {
        Self::new(rejection.status(), rejection.body_text())
    }
}

impl From<PathRejection> for ApiError {
    fn from(rejection: PathRejection) -> Self {
        Self::new(rejection.status(), rejection.body_text())
    }
}

impl From<QueryRejection> for ApiError {
    fn from(rejection: QueryRejection) -> Self {
        Self::new(rejection.status(), rejection.body_text())
    }
}

impl From<io::Error> for ApiError {
    fn from(error: io::Error) -> Self {
        anyhow::Error::from(error).into()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        if error.is::<auth::Ended>() {
            return auth::signed_out();
        }
        error!("request failed: {error:#}");
        if is_disk_full(&error) {
            return Self::new(
                StatusCode::INSUFFICIENT_STORAGE,
                "The disk of the server is full.",
            );
        }
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Something went wrong. The server log has the details.",
        )
    }
}

fn is_disk_full(error: &anyhow::Error) -> bool {
    let file_system = error.downcast_ref::<io::Error>().map(io::Error::kind);
    let database = error
        .downcast_ref::<rusqlite::Error>()
        .and_then(rusqlite::Error::sqlite_error_code);
    matches!(
        file_system,
        Some(io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded)
    ) || database == Some(ErrorCode::DiskFull)
}
