//! Serves the web build. Release builds have it embedded, debug builds read it from `web/dist`.

use axum::{
    http::{StatusCode, Uri, header},
    response::{Html, IntoResponse, Response},
};
use rust_embed::Embed;

#[derive(Embed)]
#[folder = "../../web/dist"]
struct WebBuild;

pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    // Vite puts a content hash in the names of these files.
    let is_hashed = path.starts_with("assets/");
    let is_page = !is_hashed
        && !path
            .rsplit('/')
            .next()
            .is_some_and(|name| name.contains('.'));

    match WebBuild::get(if is_page { "index.html" } else { path }) {
        Some(file) => {
            let cache_control = if is_hashed {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            };
            let headers = [
                (header::CONTENT_TYPE, file.metadata.mimetype()),
                (header::CACHE_CONTROL, cache_control),
            ];
            (headers, file.data).into_response()
        }
        None if is_page => (
            StatusCode::SERVICE_UNAVAILABLE,
            "This build has no web app. Run `npm ci` and `npm run build` in web/, then build Piggy again.\n",
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "Not found\n").into_response(),
    }
}

/// Answers what an app shares if the service worker did not get it, for example because it is from an older version.
/// Nobody may be signed in, so nothing is stored. The page says so, and what to do.
pub async fn refuse_share() -> impl IntoResponse {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Html(include_str!("share.html")),
    )
}
