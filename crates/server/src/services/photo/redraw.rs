//! Draws an image again, upright and small enough for a network. This is the only place where Piggy decodes images.

use std::io::Cursor;

use image::{
    DynamicImage, ImageDecoder, ImageEncoder, ImageError, ImageFormat, ImageReader, Limits,
    RgbImage, RgbaImage,
    codecs::{
        jpeg::JpegEncoder,
        png::{CompressionType, FilterType, PngEncoder},
    },
    metadata::Orientation,
};

use super::{Clean, Kind, Limits as Most, Photo, Problem};

/// The same number as in the catalog. Most phones take photos of up to 50 million.
const MAX_PIXELS: u64 = 64_000_000;
/// For the pixels, in bytes. The file, and the smaller image, come on top of that.
const MAX_MEMORY: u64 = 256_000_000;
/// The longer side, in pixels. Nobody gets to see more of it: the apps show images of up to 2,000 pixels.
const MAX_SIDE: u32 = 4_000;
/// From 1 to 100. A photo looks better with fewer pixels than with a lower one.
const QUALITY: u8 = 90;

/// The image as a JPEG file, or as a PNG file if something of it is transparent, within the limits of the network.
pub fn redraw(clean: &Clean, most: Most) -> Result<Photo, Problem> {
    let limit = most.bytes;
    let pixels = clean.width as u64 * clean.height as u64;
    if pixels > MAX_PIXELS {
        return Err(Problem::TooLarge);
    }
    let (mut image, colors) = decode(clean)?;
    if let Some(small) = smaller(&image, MAX_SIDE.min(most.side)) {
        image = small;
    }
    let is_opaque = |image: &RgbaImage| image.pixels().all(|pixel| pixel[3] == 255);
    if image.as_rgba8().is_some_and(is_opaque) {
        // Many programs save every image as if it was transparent.
        image = image.into_rgb8().into();
    }
    image
        .apply_orientation(Orientation::from_exif(clean.turn).unwrap_or(Orientation::NoTransforms));
    // A profile can be as large as an image. Without it, the colors are a bit different.
    let colors = colors.filter(|colors| colors.len() <= limit / 4);
    let mut side = image.width().max(image.height());
    let mut small = None;
    loop {
        let drawn = small.as_ref().unwrap_or(&image);
        let (mime, bytes) = encode(drawn, colors.as_deref()).map_err(|_| Problem::Unreadable)?;
        if bytes.len() <= limit {
            return Ok(Photo {
                mime,
                bytes,
                width: drawn.width() as usize,
                height: drawn.height() as usize,
            });
        }
        // Half of the pixels need about half of the bytes.
        let part = (limit as f64 / bytes.len() as f64).sqrt() * 0.95;
        side = (f64::from(side) * part.min(0.9)) as u32;
        if side == 0 {
            return Err(Problem::TooLarge);
        }
        small = smaller(&image, side);
    }
}

/// Eight bits for each color, and what the colors mean.
fn decode(clean: &Clean) -> Result<(DynamicImage, Option<Vec<u8>>), Problem> {
    let format = ImageFormat::from_mime_type(clean.mime).ok_or(Problem::Unreadable)?;
    let mut reader = ImageReader::with_format(Cursor::new(&clean.bytes), format);
    let mut limits = Limits::no_limits();
    limits.max_alloc = Some(MAX_MEMORY);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| Problem::Unreadable)?;
    let color = decoder.color_type();
    let is_deep = color.bytes_per_pixel() > color.channel_count();
    // What the decoders hold on top of the pixels that come out.
    let factor = match (format, &clean.kind) {
        (ImageFormat::Jpeg, Kind::Progressive) => 3,
        (ImageFormat::WebP, _) => 2,
        _ if is_deep => 2,
        _ => 1,
    };
    if decoder.total_bytes().saturating_mul(factor) > MAX_MEMORY {
        return Err(Problem::TooLarge);
    }
    // The pixels are red, green and blue now, also if the file had other ones.
    let colors = decoder.icc_profile().ok().flatten();
    let colors = colors.filter(|colors| colors.get(16..20) == Some(b"RGB "));
    let image = DynamicImage::from_decoder(decoder).map_err(|_| Problem::Unreadable)?;
    let image = match image.color().has_alpha() {
        true => image.into_rgba8().into(),
        false => image.into_rgb8().into(),
    };
    Ok((image, colors))
}

/// Returns the type, too.
fn encode(
    image: &DynamicImage,
    colors: Option<&[u8]>,
) -> image::ImageResult<(&'static str, Vec<u8>)> {
    let mut bytes = Vec::new();
    let mime = if image.color().has_alpha() {
        let (compression, filter) = (CompressionType::Default, FilterType::Adaptive);
        let encoder = PngEncoder::new_with_quality(&mut bytes, compression, filter);
        write(image, colors, encoder)?;
        "image/png"
    } else {
        let encoder = JpegEncoder::new_with_quality(&mut bytes, QUALITY);
        write(image, colors, encoder)?;
        "image/jpeg"
    };
    Ok((mime, bytes))
}

fn write(
    image: &DynamicImage,
    colors: Option<&[u8]>,
    mut encoder: impl ImageEncoder,
) -> image::ImageResult<()> {
    if let Some(colors) = colors {
        let set = encoder.set_icc_profile(colors.to_vec());
        set.map_err(ImageError::Unsupported)?;
    }
    image.write_with_encoder(encoder)
}

/// `None` if the longer side has at most this many pixels.
fn smaller(image: &DynamicImage, side: u32) -> Option<DynamicImage> {
    let (width, height) = (image.width(), image.height());
    let longer = width.max(height);
    if longer <= side {
        return None;
    }
    let scaled = |length: u32| (u64::from(length) * u64::from(side) / u64::from(longer)).max(1);
    let (small_width, small_height) = (scaled(width) as u32, scaled(height) as u32);
    let bytes = shrink(
        image.as_bytes(),
        usize::from(image.color().channel_count()),
        (width as usize, height as usize),
        (small_width as usize, small_height as usize),
    );
    if image.color().has_alpha() {
        RgbaImage::from_raw(small_width, small_height, bytes).map(DynamicImage::from)
    } else {
        RgbImage::from_raw(small_width, small_height, bytes).map(DynamicImage::from)
    }
}

/// Each pixel becomes the average of all that it stands for. The more transparent one of these is, the less its color
/// counts, because nobody sees that. The functions of the `image` crate do not do this, or need much more memory.
fn shrink(
    pixels: &[u8],
    channels: usize,
    (width, height): (usize, usize),
    (small_width, small_height): (usize, usize),
) -> Vec<u8> {
    let columns: Vec<_> = shares(width, small_width).collect();
    // The sums of a row, and of the one after it. There is a place more, for the rest of the last pixel.
    let mut row = vec![[0_f32; 4]; small_width + 1];
    let mut next = row.clone();
    let mut done = 0;
    let mut small = Vec::with_capacity(small_width * small_height * channels);
    let mut finish = |row: &[[f32; 4]]| {
        for [red, green, blue, alpha] in &row[..small_width] {
            let color = |sum: &f32| (sum / alpha.max(f32::MIN_POSITIVE) + 0.5) as u8;
            let pixel = [color(red), color(green), color(blue), (alpha + 0.5) as u8];
            small.extend(&pixel[..channels]);
        }
    };
    let lines = pixels.chunks_exact(width * channels);
    for ((y, share, rest), line) in shares(height, small_height).zip(lines) {
        if y > done {
            finish(&row);
            row.copy_from_slice(&next);
            next.fill([0.0; 4]);
            done = y;
        }
        for ((x, left, right), pixel) in columns.iter().zip(line.chunks_exact(channels)) {
            let alpha = pixel.get(3).map_or(255.0, |alpha| f32::from(*alpha));
            let color = |index: usize| f32::from(pixel[index]) * alpha;
            let values = [color(0), color(1), color(2), alpha];
            for (index, value) in values.iter().enumerate() {
                row[*x][index] += value * left * share;
                row[x + 1][index] += value * right * share;
                next[*x][index] += value * left * rest;
                next[x + 1][index] += value * right * rest;
            }
        }
    }
    finish(&row);
    small
}

/// For each of the pixels in a line: to which one it goes in a shorter line, and how much of that one it is. What is
/// left belongs to the one after that.
fn shares(length: usize, shorter: usize) -> impl Iterator<Item = (usize, f32, f32)> {
    let scale = shorter as f64 / length as f64;
    (0..length).map(move |index| {
        let (start, end) = (index as f64 * scale, (index + 1) as f64 * scale);
        let to = (start as usize).min(shorter - 1);
        let edge = (to + 1) as f64;
        let share = end.min(edge) - start;
        (to, share as f32, (end - edge).max(0.0) as f32)
    })
}

#[cfg(test)]
mod tests {
    use image::{ImageFormat::*, Rgb, Rgba};

    use super::*;
    use crate::services::photo::{
        self, clean,
        tests::{chunk, described, exif},
    };

    const RED: Rgb<u8> = Rgb([250, 0, 0]);
    const GREEN: Rgb<u8> = Rgb([0, 250, 0]);
    const BLUE: Rgb<u8> = Rgb([0, 0, 250]);
    const WHITE: Rgb<u8> = Rgb([250; 3]);
    /// Larger than all images of these tests.
    const ENOUGH: usize = 1_000_000;

    fn file(image: impl Into<DynamicImage>, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image.into().write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    /// The same file, but the camera was held in another way.
    fn turned(mut file: Vec<u8>, format: ImageFormat, turn: u8) -> Vec<u8> {
        match format {
            Jpeg => drop(file.splice(2..2, exif(turn, true))),
            Png => drop(file.splice(33..33, chunk(b"eXIf", &described(turn, false)))),
            _ => {
                let described = described(turn, true);
                file.extend(b"EXIF");
                file.extend((described.len() as u32).to_le_bytes());
                file.extend(&described);
                file.extend(vec![0; described.len() % 2]);
            }
        }
        file
    }

    /// Not even PNG makes much of this smaller.
    fn noise(width: u32, height: u32) -> RgbImage {
        let mut number = 1_u32;
        RgbImage::from_fn(width, height, |_, _| {
            number = number.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let [red, green, blue, _] = number.to_be_bytes();
            Rgb([red, green, blue])
        })
    }

    /// The image, and what its file says about itself.
    fn read(photo: &Photo) -> DynamicImage {
        let image = image::load_from_memory(&photo.bytes).unwrap();
        let size = (image.width() as usize, image.height() as usize);
        assert_eq!(size, (photo.width, photo.height));
        assert_eq!(clean(photo.mime, &photo.bytes).unwrap().bytes, photo.bytes);
        image
    }

    fn is_near(one: &[u8], other: &[u8]) -> bool {
        one.iter()
            .zip(other)
            .all(|(one, other)| one.abs_diff(*other) < 12)
    }

    fn prepare(mime: &str, bytes: Vec<u8>, limit: usize) -> Result<Photo, Problem> {
        let side = u32::MAX;
        photo::prepare(mime, bytes, Most { bytes: limit, side })
    }

    #[test]
    fn a_turned_image_becomes_upright() {
        let image = RgbImage::from_fn(48, 32, |x, y| match (x < 24, y < 16) {
            (true, true) => RED,
            (false, true) => GREEN,
            (true, false) => BLUE,
            (false, false) => WHITE,
        });
        // The first line of the file, and then the last one, as Exif describes them.
        let upright = [
            (2, [GREEN, RED, WHITE, BLUE]),
            (3, [WHITE, BLUE, GREEN, RED]),
            (4, [BLUE, WHITE, RED, GREEN]),
            (5, [RED, BLUE, GREEN, WHITE]),
            (6, [BLUE, RED, WHITE, GREEN]),
            (7, [WHITE, GREEN, BLUE, RED]),
            (8, [GREEN, WHITE, RED, BLUE]),
        ];
        for format in [Jpeg, Png, WebP] {
            for (turn, corners) in upright {
                let file = turned(file(image.clone(), format), format, turn);
                let photo = prepare(format.to_mime_type(), file, ENOUGH).unwrap();
                assert_eq!(photo.mime, "image/jpeg");
                let size = if turn > 4 { (32, 48) } else { (48, 32) };
                assert_eq!((photo.width, photo.height), size);
                let image = read(&photo).into_rgb8();
                let (right, bottom) = (image.width() - 4, image.height() - 4);
                let places = [(4, 4), (right, 4), (4, bottom), (right, bottom)];
                for ((x, y), color) in places.into_iter().zip(corners) {
                    let pixel = image.get_pixel(x, y);
                    assert!(is_near(&pixel.0, &color.0), "{format:?} {turn}: {pixel:?}");
                }
            }
        }
    }

    #[test]
    fn a_large_image_becomes_smaller() {
        for format in [Jpeg, Png, WebP] {
            let file = file(noise(300, 200), format);
            assert!(file.len() > 30_000);
            let photo = prepare(format.to_mime_type(), file, 30_000).unwrap();
            assert_eq!(photo.mime, "image/jpeg");
            // Not smaller than it has to be.
            assert!((15_000..=30_000).contains(&photo.bytes.len()));
            assert!((60..300).contains(&photo.width));
            assert!((photo.width * 2).abs_diff(photo.height * 3) <= 3);
            read(&photo);
        }
        // Even if that leaves nothing of it.
        let file = file(noise(300, 200), Png);
        assert_eq!(prepare("image/png", file, 10), Err(Problem::TooLarge));
    }

    #[test]
    fn an_image_has_no_more_pixels_than_anybody_sees() {
        let file = turned(file(noise(5_000, 50), Png), Png, 6);
        let photo = prepare("image/png", file, ENOUGH).unwrap();
        assert_eq!((photo.width, photo.height), (40, 4_000));
    }

    #[test]
    fn a_side_that_is_too_long_becomes_shorter() {
        let file = file(noise(300, 20), Png);
        let with_side = |side| {
            let most = Most {
                bytes: ENOUGH,
                side,
            };
            photo::prepare("image/png", file.clone(), most).unwrap()
        };
        assert_eq!(with_side(300).bytes, file);
        let small = with_side(299);
        assert_eq!((small.width, small.height), (299, 19));
        read(&small);
    }

    #[test]
    fn every_other_image_stays_as_it_is() {
        for format in [Jpeg, Png, WebP] {
            let (file, mime) = (file(noise(30, 20), format), format.to_mime_type());
            let photo = prepare(mime, file.clone(), file.len()).unwrap();
            assert_eq!((photo.mime, photo.width, photo.height), (mime, 30, 20));
            assert_eq!(photo.bytes, file);
            let upright = turned(file.clone(), format, 1);
            assert_eq!(prepare(mime, upright, file.len()), Ok(photo));
        }
    }

    #[test]
    fn a_transparent_image_stays_transparent() {
        // What nobody sees is black in most files.
        let noise = noise(200, 200);
        let image = RgbaImage::from_fn(200, 200, |x, y| {
            let is_seen = (x / 5 + y / 5) % 2 == 0;
            let light = noise.get_pixel(x, y)[0] % 10;
            Rgba(if is_seen {
                [255 - light, 200, 100, 255]
            } else {
                [0; 4]
            })
        });
        for format in [Png, WebP] {
            let file = file(image.clone(), format);
            let limit = file.len() / 2;
            let small = prepare(format.to_mime_type(), file.clone(), limit).unwrap();
            let turned = turned(file, format, 6);
            let turned = prepare(format.to_mime_type(), turned, ENOUGH).unwrap();
            assert!(small.width < 200 && turned.width == 200);
            for photo in [small, turned] {
                assert_eq!(photo.mime, "image/png");
                let image = read(&photo).into_rgba8();
                let clear = image.pixels().filter(|pixel| pixel[3] == 0).count();
                assert!(clear > image.pixels().len() / 5);
                // Its edges are not darker.
                let mut seen = image.pixels().filter(|pixel| pixel[3] > 20);
                assert!(seen.all(|pixel| is_near(&pixel.0[..3], &[250, 200, 100])));
            }
        }
        // It could be transparent, but is not.
        let opaque = DynamicImage::from(noise).into_rgba8();
        let photo = prepare("image/png", file(opaque, Png), 30_000).unwrap();
        assert_eq!(photo.mime, "image/jpeg");
    }

    #[test]
    fn an_animated_image_never_becomes_a_still_one() {
        let mut png = file(noise(30, 20), Png);
        png.splice(33..33, chunk(b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]));
        let mut webp = file(noise(30, 20), WebP);
        webp.extend(b"ANIM\x06\0\0\0\0\0\0\0\0\0");
        let length = webp.len() as u32 - 8;
        webp[4..8].copy_from_slice(&length.to_le_bytes());
        for (mime, file, format) in [("image/png", png, Png), ("image/webp", webp, WebP)] {
            for turn in [1, 6] {
                let turned = turned(file.clone(), format, turn);
                let photo = prepare(mime, turned.clone(), file.len()).unwrap();
                assert_eq!((photo.mime, &photo.bytes), (mime, &file));
                let refused = prepare(mime, turned, file.len() - 1);
                assert_eq!(refused, Err(Problem::Animated));
            }
        }
    }

    /// The file says how many it has before Piggy needs memory for them.
    #[test]
    fn an_image_with_too_many_pixels_is_refused() {
        let image = |width: u32, height: u32, depth: u8| {
            let size = [width.to_be_bytes(), height.to_be_bytes()].concat();
            let head = chunk(b"IHDR", &[&size[..], &[depth, 2, 0, 0, 0]].concat());
            let mut file = file(noise(3, 2), Png);
            file.splice(8..33, head);
            prepare("image/png", file, 10)
        };
        assert_eq!(image(8_001, 8_000, 8), Err(Problem::TooLarge));
        assert_eq!(image(u32::MAX, u32::MAX, 8), Err(Problem::TooLarge));
        // It may have this many, but then they are missing.
        assert_eq!(image(8_000, 8_000, 8), Err(Problem::Unreadable));
        // These need more memory for each pixel.
        assert_eq!(image(5_000, 5_000, 16), Err(Problem::TooLarge));
        assert_eq!(image(4_000, 5_000, 16), Err(Problem::Unreadable));
        let mut progressive = file(noise(16, 16), Jpeg);
        let start = progressive.windows(2).position(|pair| pair == b"\xFF\xC0");
        let size = start.unwrap() + 5;
        progressive[size - 4] = 0xC2;
        progressive[size..size + 4].copy_from_slice(&[0x17, 0x70, 0x17, 0x70]);
        let limit = progressive.len() - 1;
        let refused = prepare("image/jpeg", progressive, limit);
        assert_eq!(refused, Err(Problem::TooLarge));
    }

    #[test]
    fn colors_keep_their_meaning() {
        let with_colors = |length: usize| {
            let mut colors = vec![7; length];
            colors[16..20].copy_from_slice(b"RGB ");
            let mut file = Vec::new();
            let mut encoder = JpegEncoder::new(&mut file);
            encoder.set_icc_profile(colors.clone()).unwrap();
            noise(48, 32).write_with_encoder(encoder).unwrap();
            let photo = prepare("image/jpeg", turned(file, Jpeg, 3), 20_000).unwrap();
            let mut decoder = ImageReader::with_format(Cursor::new(&photo.bytes), Jpeg)
                .into_decoder()
                .unwrap();
            (decoder.icc_profile().unwrap(), colors)
        };
        let (kept, colors) = with_colors(500);
        assert_eq!(kept, Some(colors));
        // There would be no place for the image.
        assert_eq!(with_colors(5_001).0, None);
    }

    #[test]
    fn the_colors_of_a_smaller_image_are_averages() {
        let line = |colors: &[u8]| -> Vec<u8> { colors.iter().flat_map(|c| [*c; 3]).collect() };
        let small = shrink(&line(&[0, 100, 200, 50, 90, 10]), 3, (6, 1), (3, 1));
        assert_eq!(small, line(&[50, 125, 50]));
        // One and a half of them each.
        let small = shrink(&line(&[0, 90, 210]), 3, (3, 1), (2, 1));
        assert_eq!(small, line(&[30, 170]));
        // The same from top to bottom.
        let small = shrink(&line(&[0, 90, 210]), 3, (1, 3), (1, 2));
        assert_eq!(small, line(&[30, 170]));
        // White stays white.
        for side in 1..40 {
            let small = shrink(&[255; 40 * 40 * 4], 4, (40, 40), (side, side));
            assert_eq!(small, vec![255; side * side * 4]);
        }
    }
}
