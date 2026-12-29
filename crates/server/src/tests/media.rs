use std::{fs, io, os::unix::fs::PermissionsExt};

use futures_util::stream;

use super::{
    sync::{Browser, delete, id, save},
    *,
};
use crate::{id::Id, media::MediaDir};

/// The start of a PNG file with 3 x 2 pixels, which is all that Piggy looks at.
pub const PNG: &[u8] =
    b"\x89PNG\r\n\x1A\n\0\0\0\x0DIHDR\0\0\0\x03\0\0\0\x02\x08\x02\0\0\0\0\0\0\0\0\0\0\0";
/// How many bytes of a video the tests upload in parts.
pub const MOVIE: usize = 100;
pub const MP4: &[u8] = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom0123456789";

pub async fn upload(browser: &Browser<'_>, id: &str, body: impl Into<Body>) -> Response<Body> {
    let path = format!("/api/media/{id}");
    browser.send(Method::PUT, &path, body).await
}

pub async fn upload_png(browser: &Browser<'_>, id: &str) -> Value {
    let mut response = upload(browser, id, PNG).await;
    assert_eq!(response.status(), StatusCode::OK);
    json_body(&mut response).await
}

async fn download(browser: &Browser<'_>, id: &str) -> Response<Body> {
    let path = format!("/api/media/{id}");
    browser.send(Method::GET, &path, Body::empty()).await
}

fn with_media(segment_id: &str, media: &[&str]) -> Value {
    json!({ "id": segment_id, "text": "Look", "media_ids": media })
}

fn files(server: &Server) -> Vec<String> {
    let entries = fs::read_dir(server.media_dir()).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    names.collect()
}

#[tokio::test]
async fn an_image_can_be_uploaded_and_shown() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let image = id();
    let row = upload_png(&browser, &image).await;
    let data = json!({
        "mime": "image/png", "size": PNG.len(), "width": 3, "height": 2,
        "alt_text": "", "alt_source": "none", "alt_problem": null,
    });
    assert_eq!(
        row,
        json!({ "entity": "media", "id": image, "seq": 1, "data": data })
    );
    assert_eq!(browser.pull(0, false).await, (vec![row.clone()], 1));

    let mut response = download(&browser, &image).await;
    assert_eq!(header_value(&response, header::CONTENT_TYPE), "image/png");
    assert_eq!(header_value(&response, header::CACHE_CONTROL), "no-store");
    assert_eq!(
        header_value(&response, header::X_CONTENT_TYPE_OPTIONS),
        "nosniff"
    );
    assert_eq!(read_body(&mut response).await, PNG);
    let file = server.media_dir().join(&image).metadata().unwrap();
    assert_eq!(file.permissions().mode() & 0o777, 0o600);

    // The browser did not get the answer, and sends it again. A file never changes.
    let mut response = upload(&browser, &image, MP4).await;
    assert_eq!(json_body(&mut response).await, row);
    assert_eq!(files(&server), [image]);
}

#[tokio::test]
async fn videos_can_be_read_in_parts() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let video = id();
    upload(&browser, &video, MP4).await;
    let request = Request::get(format!("/api/media/{video}"))
        .header(header::COOKIE, &browser.cookie)
        .header(header::RANGE, "bytes=4-7")
        .body(Body::empty())
        .unwrap();
    let mut response = server.send(request).await;
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(header_value(&response, header::CONTENT_TYPE), "video/mp4");
    assert_eq!(read_body(&mut response).await, "ftyp");
}

#[tokio::test]
async fn refused_and_interrupted_uploads_leave_nothing() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    for body in ["<!doctype html><script>alert(1)</script>", "<svg/>", ""] {
        let response = upload(&browser, &id(), body).await;
        assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert!(error(response).await.contains("JPEG"));
    }

    let chunks = [Ok(PNG), Err(io::Error::other("connection lost"))];
    let body = Body::from_stream(stream::iter(chunks));
    let response = upload(&browser, &id(), body).await;
    assert_eq!(response.status(), StatusCode::REQUEST_TIMEOUT);

    let request = Request::put(format!("/api/media/{}", id()))
        .header(header::ORIGIN, ORIGIN)
        .header(header::COOKIE, &browser.cookie)
        .header(header::CONTENT_LENGTH, 1024 * 1024 * 1024 + 1)
        .body(Body::empty())
        .unwrap();
    let response = server.send(request).await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert!(error(response).await.contains("1 GB"));

    for path in ["/api/media/..%2Fpiggy.db", "/api/media/piggy.db"] {
        let response = browser.send(Method::PUT, path, PNG).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
    }
    let response = download(&browser, &id()).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    assert_eq!(files(&server), [""; 0]);
    assert_eq!(server.sql("SELECT count(*) FROM media").await, 0);
}

#[tokio::test]
async fn a_post_never_refers_to_a_missing_file() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let (post, first, image, missing) = (id(), id(), id(), id());
    upload_png(&browser, &image).await;
    let segments = [with_media(&first, &[&missing, &image])];
    let (error, row) = browser.push(save(&post, &[], &segments)).await;
    assert!(error.as_str().unwrap().contains("left out"), "{error}");
    assert_eq!(
        row["data"]["segments"],
        json!([with_media(&first, &[&image])])
    );
}

#[tokio::test]
async fn a_file_is_deleted_only_when_no_browser_can_still_use_it() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    let (post, first, image) = (id(), id(), id());
    let with_image = [with_media(&first, &[&image])];
    let without_image = [with_media(&first, &[])];

    // Uploaded, but the post that uses it is still in the outbox.
    upload_png(&laptop, &image).await;
    phone.catch_up().await;
    server.clean_up().await;
    assert_eq!(files(&server), [&*image]);

    // The laptop removes the image while the phone is offline with an edit that uses it elsewhere.
    laptop.push(save(&post, &[], &with_image)).await;
    phone.catch_up().await;
    let removal = save(&post, &with_image, &without_image);
    laptop.push(removal).await;
    laptop.catch_up().await;
    server.clean_up().await;
    assert_eq!(files(&server), [&*image]);
    let (other_post, second) = (id(), id());
    let segments = [with_media(&second, &[&image])];
    let (error, _) = phone.push(save(&other_post, &[], &segments)).await;
    assert_eq!(error, Value::Null);

    // It is in use again, although both browsers have seen the removal.
    laptop.catch_up().await;
    phone.catch_up().await;
    server.clean_up().await;
    assert_eq!(files(&server), [&*image]);

    // Undo can bring a deleted post back.
    phone.push(delete(&other_post, &segments)).await;
    laptop.catch_up().await;
    phone.catch_up().await;
    server.clean_up().await;
    assert_eq!(files(&server), [&*image]);

    let empty = [with_media(&second, &[])];
    phone.push(save(&other_post, &segments, &empty)).await;
    laptop.catch_up().await;
    server.clean_up().await;
    assert_eq!(files(&server), [&*image]);
    phone.catch_up().await;
    let (_, seq) = laptop.pull(0, false).await;
    server.clean_up().await;
    assert_eq!(files(&server), [""; 0]);
    let (rows, _) = laptop.pull(seq, false).await;
    assert_eq!(rows[0]["id"], *image);
    assert_eq!(rows[0]["data"], Value::Null);
}

#[tokio::test]
async fn a_browser_whose_session_expired_does_not_hold_the_cleanup_back() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    upload_png(&laptop, &id()).await;
    server
        .sql("UPDATE session SET expires_at = unixepoch() RETURNING 1")
        .await;
    server.clean_up().await;
    assert_eq!(files(&server), [""; 0]);
}

#[test]
fn files_have_absolute_paths() {
    let data_dir = tempfile::tempdir().unwrap();
    let here = std::env::current_dir().unwrap();
    let root: PathBuf = here.components().skip(1).map(|_| "..").collect();
    let relative = root.join(data_dir.path().strip_prefix("/").unwrap());
    let media = MediaDir::open(&relative).unwrap();
    assert!(media.file(Id::new()).is_absolute());
}

#[tokio::test]
async fn a_start_removes_unfinished_uploads_only() {
    let server = Server::new();
    // Its row can be in a database that is restored later.
    let unknown = id();
    for name in ["upload-abc", &unknown] {
        fs::write(server.media_dir().join(name), "x").unwrap();
    }
    assert_eq!(files(&server.restart()), [unknown]);
}

#[tokio::test]
async fn cleanup_runs_once_a_day_when_a_browser_syncs() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    // The first cleanup after the start.
    browser.catch_up().await;
    upload_png(&browser, &id()).await;
    browser.catch_up().await;
    assert_eq!(files(&server).len(), 1);

    let yesterday = Instant::now().checked_sub(Duration::from_secs(86_400));
    *server.app.last_cleanup.lock().unwrap() = yesterday;
    browser.catch_up().await;
    assert_eq!(files(&server), [""; 0]);
}

#[tokio::test]
async fn a_browser_sees_that_a_backup_was_restored_before_the_cleanup_adds_changes() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    // The first cleanup after the start.
    browser.catch_up().await;
    upload_png(&browser, &id()).await;
    browser.catch_up().await;
    let (_, latest) = browser.pull(0, false).await;
    let cookie = browser.cookie;

    // The backup lacks the last change of the browser. Deleting the unused file would hide that.
    let server = server.restart();
    let browser = server.browser(&cookie);
    // Twice, because an answer can get lost.
    for _ in 0..2 {
        assert_eq!(browser.pull(latest + 1, true).await, (vec![], latest));
    }
    let (rows, seq) = browser.pull(0, false).await;
    assert_eq!((rows.len(), seq), (1, latest));
    assert_eq!(files(&server).len(), 1);
    assert_eq!(browser.pull(latest, true).await, (vec![], latest));
    assert_eq!(files(&server), [""; 0]);
}
