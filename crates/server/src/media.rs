use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use axum::{
    Json,
    body::Body,
    extract::{Path as UrlPath, Request, State, rejection::PathRejection},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower_http::services::ServeFile;

use crate::{
    http::{ApiError, App},
    id::Id,
    post,
    sync::{Entity, Row, read_row, touch},
};

/// The web app checks this too, before it stores a file.
const MAX_SIZE: u64 = 1024 * 1024 * 1024;
/// How long an upload may stand still. Browsers that disappear do not always close the connection.
const STALLED: Duration = Duration::from_secs(60);
const UPLOAD_PREFIX: &str = "upload-";
/// In characters.
const MAX_ALT_TEXT: usize = 100_000;

#[derive(Serialize)]
pub struct Media {
    pub mime: String,
    pub size: i64,
    width: Option<i64>,
    height: Option<i64>,
    pub alt_text: String,
}

impl Media {
    /// What `piggy_rules` needs to know.
    pub fn to_check(&self, alt_text: &str) -> piggy_rules::Media {
        let pixels = |side: Option<i64>| side.and_then(|side| side.try_into().ok());
        piggy_rules::Media {
            mime: self.mime.clone(),
            bytes: self.size as u64,
            width: pixels(self.width),
            height: pixels(self.height),
            alt_text: alt_text.to_owned(),
        }
    }

    pub fn is_video(&self) -> bool {
        self.mime.starts_with("video/")
    }

    /// For a file name.
    pub fn extension(&self) -> &str {
        match &*self.mime {
            "image/jpeg" => "jpg",
            "video/quicktime" => "mov",
            mime => mime.rsplit('/').next().unwrap_or_default(),
        }
    }
}

/// The files, named after the ids of their rows.
#[derive(Clone)]
pub struct MediaDir(PathBuf);

impl MediaDir {
    /// Only the current user can read what is in `data_dir`.
    pub fn open(data_dir: &Path) -> io::Result<Self> {
        let path = data_dir.join("media");
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }

    pub fn file(&self, id: Id) -> PathBuf {
        self.0.join(id.to_string())
    }

    /// A new file that is deleted when it is dropped.
    fn upload(&self) -> io::Result<NamedTempFile> {
        tempfile::Builder::new()
            .prefix(UPLOAD_PREFIX)
            .tempfile_in(&self.0)
    }

    /// Gives an upload its final name. After this, not even a power failure can lose it.
    fn keep(&self, upload: NamedTempFile, id: Id) -> io::Result<()> {
        upload.persist(self.file(id))?;
        File::open(&self.0)?.sync_all()
    }

    /// It is fine if the file is gone already.
    pub fn remove(&self, id: Id) -> io::Result<()> {
        match std::fs::remove_file(self.file(id)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// Removes uploads that a crash interrupted. Leaves files without a row alone: they may belong to a
    /// database that is about to be restored.
    pub fn remove_unfinished(&self) -> io::Result<()> {
        for entry in std::fs::read_dir(&self.0)? {
            let entry = entry?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with(UPLOAD_PREFIX)
            {
                std::fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }
}

pub fn read(conn: &Connection, id: Id) -> rusqlite::Result<Option<Media>> {
    conn.query_row(
        "SELECT mime, size, width, height, alt_text FROM media WHERE id = ?1",
        [id],
        |row| {
            Ok(Media {
                mime: row.get(0)?,
                size: row.get(1)?,
                width: row.get(2)?,
                height: row.get(3)?,
                alt_text: row.get(4)?,
            })
        },
    )
    .optional()
}

/// Notes that a post uses the file, and takes back that the cleanup found it unused.
pub fn mark_used(conn: &Connection, id: Id) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE media SET used = 1, unused_seq = NULL
         WHERE id = ?1 AND (used = 0 OR unused_seq IS NOT NULL)",
        [id],
    )?;
    Ok(())
}

/// Merges an edit of the alt text that started from `base`. A text that loses becomes a copy on the
/// post. Brings a deleted post back. Returns what to tell the user, if the edit was refused.
pub fn save_alt_text(
    conn: &Connection,
    id: Id,
    post_id: Id,
    base: &str,
    mine: &str,
) -> rusqlite::Result<Option<String>> {
    if mine.chars().count() > MAX_ALT_TEXT {
        return Ok(Some(format!(
            "An alt text can have at most {MAX_ALT_TEXT} characters."
        )));
    }
    let (Some(media), Some(before)) = (read(conn, id)?, post::read(conn, post_id)?) else {
        return Ok(Some(
            "This alt text was not saved, because the image is no longer on the server.".into(),
        ));
    };
    // Browsers send the alt text of a new image before the post that uses it.
    let was_used: bool = conn.query_row("SELECT used FROM media WHERE id = ?1", [id], |row| {
        row.get(0)
    })?;
    if was_used && !before.uses(id) {
        return Ok(Some(
            "This alt text was not saved, because the image was removed from the post.".into(),
        ));
    }
    let mut post = before.clone();
    let alt_text = post.merge_text(id, base, &media.alt_text, mine);
    if alt_text != media.alt_text || post != before {
        post.deleted_at = None;
    }
    if post != before {
        post::write(conn, post_id, &post)?;
    }
    if alt_text != media.alt_text {
        conn.execute(
            "UPDATE media SET alt_text = ?2 WHERE id = ?1",
            (id, alt_text),
        )?;
        touch(conn, Entity::Media, id)?;
    }
    Ok(None)
}

/// `PUT /api/media/{id}`: streams the body to a file. Sending a file again changes nothing.
pub async fn upload(
    State(app): State<Arc<App>>,
    id: Result<UrlPath<Id>, PathRejection>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Row>, ApiError> {
    let UrlPath(id) = id?;
    let announced = headers.get(header::CONTENT_LENGTH);
    let announced = announced.and_then(|length| length.to_str().ok()?.parse().ok());
    if announced.is_some_and(|size: u64| size > MAX_SIZE) {
        return Err(too_large());
    }

    let upload = app.media.upload()?;
    let file = upload.reopen()?;
    let (size, sha256) = receive(body, file, MAX_SIZE).await?;
    // Answered after the last byte: browsers report an earlier answer as a lost connection.
    let Some(mime) = sniff(&head(upload.path()).await?) else {
        return Err(ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Piggy takes JPEG, PNG, GIF and WebP images, and MP4, MOV and WebM videos.",
        ));
    };

    let dir = app.media.clone();
    let row = app
        .write(move |conn| store(conn, &dir, upload, id, mime, size, sha256))
        .await??;
    Ok(Json(row))
}

/// Writes the body to the file, and returns its size and hash.
async fn receive(body: Body, file: File, max_size: u64) -> Result<(u64, [u8; 32]), ApiError> {
    let mut file = tokio::fs::File::from_std(file);
    let mut body = body.into_data_stream();
    let mut size = 0;
    let mut hash = Sha256::new();
    loop {
        let chunk = match tokio::time::timeout(STALLED, body.next()).await {
            Ok(Some(Ok(chunk))) => chunk,
            Ok(None) => break,
            Ok(Some(Err(_))) | Err(_) => {
                return Err(ApiError::new(
                    StatusCode::REQUEST_TIMEOUT,
                    "The upload was interrupted.",
                ));
            }
        };
        size += chunk.len() as u64;
        if size > max_size {
            return Err(too_large());
        }
        hash.update(&chunk);
        file.write_all(&chunk).await?;
    }
    // Reports an error of the last write, which `sync_all` does not.
    file.flush().await?;
    file.sync_all().await?;
    Ok((size, hash.finalize().into()))
}

/// The inner error is one of the file system.
fn store(
    conn: &Connection,
    dir: &MediaDir,
    upload: NamedTempFile,
    id: Id,
    mime: &str,
    size: u64,
    sha256: [u8; 32],
) -> rusqlite::Result<io::Result<Row>> {
    if read(conn, id)?.is_none() {
        let is_image = mime.starts_with("image/");
        let dimensions = is_image.then(|| imagesize::size(upload.path()).ok());
        let (width, height) = dimensions
            .flatten()
            .map(|size| (size.width as i64, size.height as i64))
            .unzip();
        if let Err(error) = dir.keep(upload, id) {
            return Ok(Err(error));
        }
        conn.execute(
            "INSERT INTO media (id, mime, size, width, height, sha256) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            (id, mime, size as i64, width, height, sha256),
        )?;
        touch(conn, Entity::Media, id)?;
    }
    read_row(conn, Entity::Media, id).map(Ok)
}

/// `GET /api/media/{id}`. Supports ranges, without which Safari plays no video.
pub async fn download(
    State(app): State<Arc<App>>,
    id: Result<UrlPath<Id>, PathRejection>,
    request: Request,
) -> Result<Response, ApiError> {
    let UrlPath(id) = id?;
    let media = app.db.call(move |conn| read(conn, id)).await?;
    let mime = media
        .map(|media| HeaderValue::try_from(media.mime))
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "This file does not exist."))?
        .map_err(anyhow::Error::from)?;
    let mut file = ServeFile::new(app.media.file(id));
    let mut response = file.try_call(request).await?.into_response();
    response.headers_mut().insert(header::CONTENT_TYPE, mime);
    Ok(response)
}

fn too_large() -> ApiError {
    ApiError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "This file is too large. The limit is 1 GB.",
    )
}

async fn head(path: &Path) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    let file = tokio::fs::File::open(path).await?;
    file.take(64).read_to_end(&mut head).await?;
    Ok(head)
}

/// The type that the first bytes show, if it is one that networks accept. Never one that a browser
/// could run, like HTML or SVG.
fn sniff(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(b"\xFF\xD8\xFF") {
        return Some("image/jpeg");
    }
    if head.starts_with(b"\x89PNG\r\n\x1A\n") {
        return Some("image/png");
    }
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        return Some("image/webp");
    }
    // The header of Matroska, which names its subset WebM.
    if head.starts_with(b"\x1A\x45\xDF\xA3") && head.windows(4).any(|bytes| bytes == b"webm") {
        return Some("video/webm");
    }
    if head.get(4..8) == Some(b"ftyp") {
        return match head.get(8..12)? {
            b"qt  " => Some("video/quicktime"),
            // Images and audio in the same container.
            b"avif" | b"avis" | b"mif1" | b"msf1" | b"M4A " | b"M4B " => None,
            brand if brand.starts_with(b"hei") || brand.starts_with(b"hev") => None,
            _ => Some("video/mp4"),
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_size_is_counted_while_it_arrives() {
        for (limit, ok) in [(10, true), (9, false)] {
            let result = receive(
                Body::from("0123456789"),
                tempfile::tempfile().unwrap(),
                limit,
            )
            .await;
            assert_eq!(result.is_ok(), ok);
        }
    }

    #[test]
    fn types_come_from_the_first_bytes() {
        for (head, mime) in [
            (&b"\xFF\xD8\xFF\xE0\0\x10JFIF"[..], Some("image/jpeg")),
            (b"\x89PNG\r\n\x1A\n\0\0\0\x0DIHDR", Some("image/png")),
            (b"GIF89a\x01\0", Some("image/gif")),
            (b"RIFF\x24\0\0\0WEBPVP8 ", Some("image/webp")),
            (b"RIFF\x24\0\0\0WAVEfmt ", None),
            (b"\0\0\0\x20ftypisom\0\0\x02\0", Some("video/mp4")),
            (b"\0\0\0\x14ftypqt  \0\0\0\0", Some("video/quicktime")),
            (b"\0\0\0\x18ftypheic\0\0\0\0", None),
            (b"\0\0\0\x1CftypM4A \0\0\0\0", None),
            (
                b"\x1A\x45\xDF\xA3\x9F\x42\x86\x81\x01\x42\x82\x84webm",
                Some("video/webm"),
            ),
            (b"\x1A\x45\xDF\xA3\x9F\x42\x82\x88matroska", None),
            (b"<svg xmlns='http://www.w3.org/2000/svg'>", None),
            (b"%PDF-1.7", None),
            (b"", None),
        ] {
            assert_eq!(sniff(head), mime, "{}", head.escape_ascii());
        }
    }
}
