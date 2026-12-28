use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    extract::{Request, State, rejection::JsonRejection},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, get, post},
};
use tracing::error;

use crate::{
    auth::{self, RateLimit},
    config::PublicUrl,
    db::Db,
    web,
};

pub struct App {
    pub db: Db,
    pub public_url: PublicUrl,
    /// Needed to choose the password. Not stored: until then, every start makes a new one.
    pub setup_code: String,
    pub rate_limit: Mutex<RateLimit>,
}

impl App {
    pub fn new(db: Db, public_url: PublicUrl) -> anyhow::Result<Arc<Self>> {
        Ok(Arc::new(Self {
            db,
            public_url,
            setup_code: auth::new_setup_code()?,
            rate_limit: Mutex::default(),
        }))
    }
}

pub fn router(app: Arc<App>) -> Router {
    let api = Router::new()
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
        .fallback_service(get(web::serve))
        .layer(middleware::from_fn_with_state(app.clone(), check_origin))
        .layer(middleware::map_response(set_default_headers))
        .with_state(app)
}

async fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "Not found.")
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
        format!("Piggy does not accept changes from this address. Open it at {expected}."),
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
            "default-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'; object-src 'none'",
        ),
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

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        error!("request failed: {error:#}");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Something went wrong. The server log has the details.",
        )
    }
}
