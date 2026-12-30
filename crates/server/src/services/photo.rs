//! Images without what cameras and programs write into them, such as the place where a photo was taken. Only what
//! changes how an image looks stays.

mod redraw;

/// An image as other people get it.
#[derive(Debug, PartialEq)]
pub struct Photo {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
    /// In pixels.
    pub width: usize,
    pub height: usize,
}

/// What a network takes at most.
#[derive(Clone, Copy)]
pub struct Limits {
    pub bytes: usize,
    /// For the longer side, in pixels.
    pub side: u32,
}

/// Why nobody gets an image.
#[derive(Debug, PartialEq)]
pub enum Problem {
    /// So nobody knows what is in it.
    Unreadable,
    /// It is too large, and would be a still picture if Piggy made it smaller.
    Animated,
    /// It needs too much memory to change it.
    TooLarge,
}

/// The parts of a file that show the image.
#[derive(Debug, PartialEq)]
struct Clean {
    mime: &'static str,
    bytes: Vec<u8>,
    kind: Kind,
    /// How the camera was held: a number from 1 to 8, as in Exif.
    turn: u8,
    /// In the file, in pixels.
    width: usize,
    height: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Still,
    /// A JPEG file that gets sharper while it loads. It needs more memory.
    Progressive,
    Animated,
}

/// An image for a network that shows photos as they are in the file, also if the camera was not held upright. If that is
/// no problem, and the image is within the limits, all of its pixels stay as they are.
pub fn prepare(mime: &str, bytes: Vec<u8>, limits: Limits) -> Result<Photo, Problem> {
    let clean = clean(mime, &bytes).ok_or(Problem::Unreadable)?;
    drop(bytes);
    let side = clean.width.max(clean.height);
    let fits = clean.bytes.len() <= limits.bytes && side <= limits.side as usize;
    match clean.kind {
        Kind::Animated if !fits => return Err(Problem::Animated),
        Kind::Animated => {}
        _ if fits && clean.turn == 1 => {}
        _ => return redraw::redraw(&clean, limits),
    }
    Ok(Photo {
        mime: clean.mime,
        bytes: clean.bytes,
        width: clean.width,
        height: clean.height,
    })
}

/// `None` if Piggy cannot read the file.
fn clean(mime: &str, bytes: &[u8]) -> Option<Clean> {
    let (mime, (bytes, kind, turn)) = match mime {
        "image/jpeg" => ("image/jpeg", jpeg(bytes)?),
        "image/png" => ("image/png", png(bytes)?),
        "image/webp" => ("image/webp", webp(bytes)?),
        _ => return None,
    };
    let size = imagesize::blob_size(&bytes).ok()?;
    Some(Clean {
        mime,
        bytes,
        kind,
        turn,
        width: size.width,
        height: size.height,
    })
}

fn jpeg(bytes: &[u8]) -> Option<(Vec<u8>, Kind, u8)> {
    const START: [u8; 2] = [0xFF, 0xD8];
    const END: [u8; 2] = [0xFF, 0xD9];
    let mut rest = bytes.strip_prefix(&START)?;
    let mut clean = START.to_vec();
    let (mut kind_of_file, mut turn) = (Kind::Still, 1);
    let mut has_pixels = false;
    // Some programs forget the end.
    while !(has_pixels && rest.is_empty()) {
        // Any number of these can come before the type.
        let filled = rest.iter().take_while(|byte| **byte == 0xFF).count();
        let kind = rest.get(filled).filter(|_| filled > 0)?;
        rest = &rest[filled + 1..];
        if *kind == END[1] {
            break;
        }
        let length = usize::from(u16::from_be_bytes([*rest.first()?, *rest.get(1)?]));
        let (segment, after) = rest.split_at_checked(length)?;
        rest = after;
        let content = segment.get(2..)?;
        let is_kept = match kind {
            0xE0 => content.starts_with(b"JFIF\0"),
            0xE1 => {
                let exif = content.strip_prefix(b"Exif\0\0");
                turn = exif.and_then(turn_of).unwrap_or(turn);
                false
            }
            0xE2 => content.starts_with(b"ICC_PROFILE\0"),
            0xEE => content.starts_with(b"Adobe"),
            0xE3..=0xEF | 0xFE => false,
            _ => true,
        };
        if is_kept {
            clean.extend([0xFF, *kind]);
            clean.extend(segment);
        }
        if matches!(kind, 0xC2 | 0xC6 | 0xCA | 0xCE) {
            kind_of_file = Kind::Progressive;
        }
        if *kind == 0xDA {
            let (pixels, after) = rest.split_at(pixels_length(rest));
            clean.extend(pixels);
            rest = after;
            has_pixels = true;
        }
    }
    clean.extend(END);
    Some((clean, kind_of_file, turn))
}

/// Up to the next marker that is not a part of the pixels.
fn pixels_length(bytes: &[u8]) -> usize {
    let mut pairs = bytes.windows(2);
    let end = pairs.position(|pair| pair[0] == 0xFF && !matches!(pair[1], 0 | 0xD0..=0xD7 | 0xFF));
    end.unwrap_or(bytes.len())
}

/// How the camera was held, if it was not upright.
fn turn_of(exif: &[u8]) -> Option<u8> {
    // Some programs write this into other files, too.
    let exif = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
    let is_little = match exif.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let number = |at: usize, length: usize| {
        let bytes = exif.get(at..at.checked_add(length)?)?;
        let add = |number: usize, byte: &u8| number << 8 | usize::from(*byte);
        Some(match is_little {
            true => bytes.iter().rev().fold(0, add),
            false => bytes.iter().fold(0, add),
        })
    };
    let list = number(4, 4)?;
    let entries = (0..number(list, 2)?).map(|index| list + 2 + index * 12);
    let mut turns = entries.filter(|entry| number(*entry, 2) == Some(0x0112));
    let turn = number(turns.next()? + 8, 2)?;
    (2..=8).contains(&turn).then_some(turn as u8)
}

fn png(bytes: &[u8]) -> Option<(Vec<u8>, Kind, u8)> {
    const START: &[u8] = b"\x89PNG\r\n\x1A\n";
    /// A program that does not know one of these shows another image.
    const KEPT: [&[u8]; 16] = [
        b"tRNS", b"cHRM", b"gAMA", b"iCCP", b"sBIT", b"sRGB", b"cICP", b"mDCV", b"cLLI", b"bKGD",
        b"hIST", b"pHYs", b"sPLT", b"acTL", b"fcTL", b"fdAT",
    ];
    let mut rest = bytes.strip_prefix(START)?;
    let mut clean = START.to_vec();
    let (mut kind_of_file, mut turn) = (Kind::Still, 1);
    loop {
        let length = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let kind = rest.get(4..8)?;
        let (chunk, after) = rest.split_at_checked(length.checked_add(12)?)?;
        rest = after;
        if kind[0].is_ascii_uppercase() || KEPT.contains(&kind) {
            clean.extend(chunk);
        }
        match kind {
            b"acTL" => kind_of_file = Kind::Animated,
            b"eXIf" => turn = turn_of(&chunk[8..]).unwrap_or(turn),
            b"IEND" => return Some((clean, kind_of_file, turn)),
            _ => {}
        }
    }
}

fn webp(bytes: &[u8]) -> Option<(Vec<u8>, Kind, u8)> {
    /// The flags for Exif and XMP data.
    const DESCRIBED: u8 = 0b1100;
    const KEPT: [&[u8]; 7] = [
        b"VP8 ", b"VP8L", b"VP8X", b"ALPH", b"ANIM", b"ANMF", b"ICCP",
    ];
    let mut rest = bytes.get(12..)?;
    let mut chunks = b"WEBP".to_vec();
    let (mut kind_of_file, mut turn) = (Kind::Still, 1);
    while !rest.is_empty() {
        let kind = rest.get(..4)?;
        let length = u32::from_le_bytes(rest.get(4..8)?.try_into().ok()?) as usize;
        // The next one starts at an even place.
        let length = length.checked_add(8)?.checked_next_multiple_of(2)?;
        let (chunk, after) = rest.split_at_checked(length)?;
        rest = after;
        match kind {
            b"ANIM" => kind_of_file = Kind::Animated,
            b"EXIF" => turn = turn_of(&chunk[8..]).unwrap_or(turn),
            _ => {}
        }
        if KEPT.contains(&kind) {
            let start = chunks.len();
            chunks.extend(chunk);
            if kind == b"VP8X" {
                *chunks.get_mut(start + 8)? &= !DESCRIBED;
            }
        }
    }
    let length = u32::try_from(chunks.len()).ok()?.to_le_bytes();
    let clean = [b"RIFF", &length[..], &chunks].concat();
    Some((clean, kind_of_file, turn))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(kind: u8, content: &[u8]) -> Vec<u8> {
        let length = (content.len() as u16 + 2).to_be_bytes();
        [&[0xFF, kind], &length[..], content].concat()
    }

    /// How the camera was held, and a place that nobody should see. For a JPEG file.
    pub(super) fn exif(turn: u8, is_little: bool) -> Vec<u8> {
        segment(
            0xE1,
            &[b"Exif\0\0", &described(turn, is_little)[..]].concat(),
        )
    }

    pub(super) fn described(turn: u8, is_little: bool) -> Vec<u8> {
        let number = |value: u32, length: usize| {
            let mut bytes = value.to_be_bytes()[4 - length..].to_vec();
            if is_little {
                bytes.reverse();
            }
            bytes
        };
        let entry = |tag: u32, kind: u32, value: Vec<u8>| {
            let entry = [number(tag, 2), number(kind, 2), number(1, 4), value].concat();
            [entry, vec![0; 2]].concat()
        };
        let start: &[u8] = if is_little { b"II" } else { b"MM" };
        [
            start.to_vec(),
            number(42, 2),
            number(8, 4),
            number(2, 2),
            entry(0x010F, 3, number(7, 2)),
            entry(0x0112, 3, number(turn.into(), 2)),
            number(0, 4),
            b"at the bakery".to_vec(),
        ]
        .concat()
    }

    /// A photo of 4 by 3 pixels, with these segments before it. Its pixels have two bytes that look like a marker.
    fn photo(described: &[Vec<u8>], end: &[u8]) -> Vec<u8> {
        [
            &[0xFF, 0xD8][..],
            &described.concat(),
            &segment(0xC0, &[8, 0, 3, 0, 4, 1, 1, 0x11, 0]),
            &segment(0xDA, &[1, 1, 0, 0, 63, 0]),
            &[1, 2, 0xFF, 0, 3, 0xFF, 0xD0, 4],
            end,
        ]
        .concat()
    }

    fn cleaned(mime: &str, bytes: &[u8]) -> (Vec<u8>, usize, usize) {
        let clean = clean(mime, bytes).unwrap();
        (clean.bytes, clean.width, clean.height)
    }

    const END: &[u8] = &[0xFF, 0xD9];

    #[test]
    fn a_photo_does_not_say_where_it_was_taken() {
        let colors = segment(0xE2, b"ICC_PROFILE\0\x01\x01colors");
        let start = segment(0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        let photo_of = |end: &[u8]| {
            photo(
                &[
                    start.clone(),
                    exif(1, true),
                    segment(0xE1, b"http://ns.adobe.com/xap/1.0/\0<place/>"),
                    segment(0xE2, b"MPF\0another photo"),
                    colors.clone(),
                    segment(0xED, b"Photoshop 3.0\0place"),
                    segment(0xFE, b"at the bakery"),
                ],
                end,
            )
        };
        let plain = photo(&[start.clone(), colors.clone()], END);
        assert_eq!(cleaned("image/jpeg", &photo_of(END)), (plain.clone(), 4, 3));
        // Phones put another photo after the end, and some programs forget the end.
        for end in [&[0xFF, 0xD9, 0xFF, 0xD8, 1, 2, 3][..], &[]] {
            assert_eq!(cleaned("image/jpeg", &photo_of(end)).0, plain);
        }
    }

    #[test]
    fn a_photo_says_how_the_camera_was_held() {
        for is_little in [true, false] {
            for turn in 1..=8 {
                let photo = photo(&[exif(turn, is_little)], END);
                assert_eq!(clean("image/jpeg", &photo).unwrap().turn, turn);
            }
        }
        for broken in [
            &b"Exif\0\0"[..],
            b"Exif\0\0II*\0\xFF\xFF\xFF\xFF",
            b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01",
        ] {
            let photo = photo(&[segment(0xE1, broken)], END);
            assert_eq!(clean("image/jpeg", &photo).unwrap().turn, 1);
        }
    }

    pub(super) fn chunk(kind: &[u8], content: &[u8]) -> Vec<u8> {
        let length = (content.len() as u32).to_be_bytes();
        let add = |sum: u32, byte: &u8| {
            (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
                (sum >> 1) ^ if sum & 1 == 1 { 0xEDB8_8320 } else { 0 }
            })
        };
        let sum = !kind.iter().chain(content).fold(u32::MAX, add);
        [&length[..], kind, content, &sum.to_be_bytes()].concat()
    }

    #[test]
    fn a_png_does_not_say_who_made_it() {
        let head = chunk(b"IHDR", &[0, 0, 0, 4, 0, 0, 0, 3, 8, 2, 0, 0, 0]);
        let image = |notes: &[Vec<u8>], end: &[u8]| {
            let notes = notes.concat();
            [
                &b"\x89PNG\r\n\x1A\n"[..],
                &head,
                &notes,
                &chunk(b"IDAT", b"pixels"),
                end,
            ]
            .concat()
        };
        let end = chunk(b"IEND", b"");
        let (see_through, colors) = (chunk(b"tRNS", &[0; 6]), chunk(b"iCCP", b"colors"));
        let described = [
            chunk(b"eXIf", b"MM"),
            see_through.clone(),
            chunk(b"tEXt", b"Author\0Baker"),
            chunk(b"iTXt", b"XML:com.adobe.xmp\0"),
            colors.clone(),
            chunk(b"tIME", &[0; 7]),
        ];
        let with_more = [&end[..], b"and a note after the end"].concat();
        assert_eq!(
            cleaned("image/png", &image(&described, &with_more)),
            (image(&[see_through, colors], &end), 4, 3)
        );
        assert_eq!(clean("image/png", &image(&[], b"")), None);
    }

    #[test]
    fn a_webp_does_not_say_who_made_it() {
        let chunk = |kind: &[u8], content: &[u8]| {
            let length = (content.len() as u32).to_le_bytes();
            let filler = vec![0; content.len() % 2];
            [kind, &length, content, &filler].concat()
        };
        let image = |flags: u8, notes: &[u8]| {
            let head = chunk(b"VP8X", &[flags, 0, 0, 0, 3, 0, 0, 2, 0, 0]);
            let content = [&b"WEBP"[..], &head, &chunk(b"VP8 ", b"odd"), notes].concat();
            let length = (content.len() as u32).to_le_bytes();
            [&b"RIFF"[..], &length, &content].concat()
        };
        let notes = [chunk(b"EXIF", b"MM*"), chunk(b"XMP ", b"<place/>")].concat();
        // Colors and transparency stay.
        assert_eq!(
            cleaned("image/webp", &image(0b11_1100, &notes)),
            (image(0b11_0000, b""), 4, 3)
        );
    }

    /// It comes from the user, but nobody knows from where the user has it.
    #[test]
    fn a_broken_image_is_not_read() {
        let files = [
            ("image/jpeg", photo(&[exif(6, true)], END)),
            (
                "image/png",
                b"\x89PNG\r\n\x1A\n\xFF\xFF\xFF\xFFIHDR".to_vec(),
            ),
            (
                "image/webp",
                b"RIFF\0\0\0\0WEBPVP8X\xFF\xFF\xFF\xFF".to_vec(),
            ),
            ("image/webp", b"RIFF\0\0\0\0WEBPVP8X\0\0\0\0".to_vec()),
        ];
        for (mime, bytes) in files {
            for length in 0..bytes.len() {
                clean(mime, &bytes[..length]);
            }
            assert_eq!(clean("image/gif", &bytes), None);
            if mime != "image/jpeg" {
                assert_eq!(clean(mime, &bytes), None);
            }
        }
        assert_eq!(clean("image/jpeg", b"\xFF\xD8\xFF"), None);
    }
}
