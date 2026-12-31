//! Images and videos as a network gets them: without what they say about the user, such as the place where a photo was
//! taken.

use reqwest::multipart::Part as FormPart;

use crate::media;
use crate::services::{
    Failure, File, Services, http,
    photo::{self, Limits, Photo, Problem},
    video::{self, Video},
};

const BROKEN_IMAGE: &str = "Piggy cannot read an image of this post, so it cannot take out what the image says about you, such as a place. Save the image again as a JPEG or PNG file, and replace it.";

/// The image as the network takes it. `large_animation` says what is wrong if that would be a still picture.
pub async fn photo(
    services: &Services,
    file: &File,
    network: &str,
    limits: Limits,
    large_animation: &str,
) -> Result<Photo, Failure> {
    let drawing = services.drawing.clone().lock_owned().await;
    let (path, mime) = (file.path.clone(), file.mime.clone());
    let photo = tokio::task::spawn_blocking(move || {
        // This goes on if nobody waits for it any more. The guides say how much memory Piggy needs, and that is for one
        // image.
        let _drawing = drawing;
        let bytes = std::fs::read(path)?;
        std::io::Result::Ok(photo::prepare(&mime, bytes, limits))
    });
    let photo = photo.await.map_err(std::io::Error::other).flatten();
    let photo = photo.map_err(|error| http::unreadable(file, &error))?;
    photo.map_err(|problem| {
        Failure::refused(match problem {
            Problem::Unreadable => BROKEN_IMAGE.to_owned(),
            Problem::Animated => large_animation.to_owned(),
            Problem::TooLarge => format!(
                "An image of this post has too many pixels for Piggy to get it ready for {network}. Save it with fewer pixels, and replace it."
            ),
        })
    })
}

pub async fn video(file: &File) -> Result<Video, Failure> {
    let path = file.path.clone();
    let video = tokio::task::spawn_blocking(move || video::read(&path)).await;
    let video = video.map_err(std::io::Error::other).flatten();
    video.map_err(|error| http::unreadable(file, &error))
}

/// The file as a part of a form, and its size in bytes.
pub async fn part(
    services: &Services,
    file: &File,
    network: &str,
    limits: Limits,
) -> Result<(FormPart, u64), Failure> {
    let (part, name, mime, size) = match &*file.mime {
        // Cameras do not make these, and they can be animated.
        "image/gif" => {
            let body = http::read(file, 0, file.size).await?;
            let part = FormPart::stream_with_length(body, file.size);
            (part, file.name.clone(), &*file.mime, file.size)
        }
        mime if mime.starts_with("video/") => {
            let Video { notes, .. } = video(file).await?;
            let hide = move |at, part: &mut [u8]| video::hide(&notes, at, part);
            let body = http::read_changed(file, hide).await?;
            let part = FormPart::stream_with_length(body, file.size);
            (part, file.name.clone(), mime, file.size)
        }
        _ => {
            let animation = format!(
                "An animated image of this post has too many pixels for {network}, and Piggy would make a still picture of it. Make it smaller yourself, and replace it."
            );
            let photo = photo(services, file, network, limits, &animation).await?;
            // It can have another type now, and the networks look at the name.
            let name = file
                .name
                .rsplit_once('.')
                .map_or(&*file.name, |(name, _)| name);
            let name = format!("{name}.{}", media::extension(photo.mime));
            let size = photo.bytes.len() as u64;
            (FormPart::bytes(photo.bytes), name, photo.mime, size)
        }
    };
    let part = part.file_name(name).mime_str(mime);
    let part = part.map_err(|_| Failure::refused(http::NO_TYPE))?;
    Ok((part, size))
}
