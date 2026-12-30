//! Uploads, with the tus protocol: <https://developers.buffer.com/guides/hosting-media.md>.

use base64::{Engine, engine::general_purpose::STANDARD};
use piggy_rules::Service;
use reqwest::{
    Method, RequestBuilder, StatusCode,
    header::{CONTENT_TYPE, HeaderMap, LOCATION},
};
use serde::Deserialize;
use url::Url;

use super::{Buffer, missing_permission, nonsense};
use crate::services::{
    Cause, Failure, File, RemoteFile,
    http::{self, Answer},
};

/// How often to go on after the connection was lost, before a part arrives.
const RETRIES: u32 = 5;

#[derive(Deserialize)]
struct Asset {
    id: String,
    status: String,
}

enum Progress {
    /// Buffer has the file up to here.
    Offset(u64),
    Done(RemoteFile),
}

impl Buffer<'_> {
    pub async fn upload(&self, organization: &str, file: &File) -> Result<RemoteFile, Failure> {
        let options = &self.services.options;
        let metadata = format!(
            "filename {},organizationId {}",
            STANDARD.encode(&file.name),
            STANDARD.encode(organization)
        );
        let uploads = options
            .buffer_uploads
            .join("uploads")
            .map_err(|_| nonsense())?;
        let start = self.tus(Method::POST, uploads).await?;
        let start = start
            .header("Upload-Length", file.size)
            .header("Upload-Metadata", metadata);
        if file.size <= options.upload_part {
            let start = start.header(CONTENT_TYPE, "application/offset+octet-stream");
            let request = http::with_file(start, file, 0, file.size).await?;
            let answer = self.send_part(request, file.size).await?;
            return asset(&answer);
        }

        let answer = self.send_part(start, 0).await?;
        let upload = location(&answer.headers, &options.buffer_uploads).ok_or_else(nonsense)?;
        let mut offset = Some(0);
        let mut failures = 0;
        loop {
            match self.go_on(&upload, file, offset).await {
                Ok(Progress::Done(file)) => return Ok(file),
                Ok(Progress::Offset(reached)) => {
                    offset = Some(reached);
                    failures = 0;
                }
                Err(failure) => {
                    let is_lost = matches!(failure.cause, Cause::Unreachable | Cause::Unclear);
                    failures += 1;
                    if !is_lost || failures > RETRIES {
                        return Err(failure);
                    }
                    offset = None;
                    tokio::time::sleep(options.upload_retry * failures).await;
                }
            }
        }
    }

    /// Sends the next part. If the offset is not known, Buffer tells how much it has.
    async fn go_on(
        &self,
        upload: &Url,
        file: &File,
        offset: Option<u64>,
    ) -> Result<Progress, Failure> {
        let offset = match offset {
            Some(offset) => offset,
            None => {
                let request = self.tus(Method::HEAD, upload.clone()).await?;
                let answer = self.send_part(request, 0).await?;
                reached(&answer.headers).ok_or_else(nonsense)?
            }
        };
        let length = file
            .size
            .saturating_sub(offset)
            .min(self.services.options.upload_part);
        let request = self.tus(Method::PATCH, upload.clone()).await?;
        let request = request
            .header(CONTENT_TYPE, "application/offset+octet-stream")
            .header("Upload-Offset", offset);
        let request = http::with_file(request, file, offset, length).await?;
        let answer = self.send_part(request, length).await?;
        if answer.status != StatusCode::NO_CONTENT {
            return asset(&answer).map(Progress::Done);
        }
        let reached = reached(&answer.headers).unwrap_or(offset + length);
        // Otherwise this would go on forever.
        if reached <= offset {
            return Err(Failure::refused("Buffer did not take the file. Try again."));
        }
        Ok(Progress::Offset(reached))
    }

    async fn tus(&self, method: Method, url: Url) -> Result<RequestBuilder, Failure> {
        let request = self.request(method, url).await?;
        Ok(request.header("Tus-Resumable", "1.0.0"))
    }

    async fn send_part(&self, request: RequestBuilder, bytes: u64) -> Result<Answer, Failure> {
        let options = &self.services.options;
        let request = request.timeout(options.answer_timeout + http::upload_time(bytes));
        let answer = http::send(Service::Buffer, "API key", &[&self.key], request).await?;
        if answer.status.is_success() {
            return Ok(answer);
        }
        if answer.status == StatusCode::FORBIDDEN && answer.body.contains("insufficient_scope") {
            return Err(missing_permission());
        }
        Err(Failure::refused(match answer.reason() {
            Some(reason) => format!("Buffer did not take the file: {reason}"),
            None => format!("Buffer did not take the file ({}).", answer.status),
        }))
    }
}

fn asset(answer: &Answer) -> Result<RemoteFile, Failure> {
    let asset: Asset = serde_json::from_str(&answer.body).map_err(|_| nonsense())?;
    if asset.status != "ready" {
        return Err(Failure::refused(
            "Buffer has the file, but cannot use it yet. Try again in a minute.",
        ));
    }
    Ok(RemoteFile {
        id: asset.id,
        ..RemoteFile::default()
    })
}

fn reached(headers: &HeaderMap) -> Option<u64> {
    headers.get("upload-offset")?.to_str().ok()?.parse().ok()
}

/// Where to send the parts. The key only goes to the server that takes the uploads.
fn location(headers: &HeaderMap, uploads: &Url) -> Option<Url> {
    let location = uploads.join(headers.get(LOCATION)?.to_str().ok()?).ok()?;
    (location.origin() == uploads.origin()).then_some(location)
}
