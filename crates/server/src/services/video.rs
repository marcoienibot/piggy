//! What Piggy knows about the video in an MP4 file: <https://developer.apple.com/documentation/quicktime-file-format>

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    path::Path,
};

/// In bytes. This part of a file has no pictures in it, only where they are.
const MAX_INDEX: u64 = 64 * 1024 * 1024;

/// A box without a meaning.
const FREE: &[u8; 4] = b"free";

/// What a file says about its video.
#[derive(Debug, Default, PartialEq)]
pub struct Video {
    /// The width and height as people see it, in pixels. `None` if the file does not say it in a way that Piggy knows.
    pub size: Option<(u32, u32)>,
    pub notes: Vec<Note>,
}

/// A box in which the file says something about how the video was made, such as the place and the phone.
#[derive(Debug, PartialEq)]
pub struct Note {
    /// Where the four bytes of its type start.
    kind: u64,
    content: Range<u64>,
}

pub fn read(path: &Path) -> io::Result<Video> {
    describe(&mut File::open(path)?)
}

fn describe(file: &mut (impl Read + Seek)) -> io::Result<Video> {
    let Some((start, index)) = index(file)? else {
        return Ok(Video::default());
    };
    Ok(Video {
        size: shown_size(&index),
        notes: notes(start, &index),
    })
}

/// Takes the notes out of a part of the file that starts at `at`. All the others stay where they are, because the file
/// says in bytes where its pictures begin.
pub fn hide(notes: &[Note], at: u64, part: &mut [u8]) {
    let end = at + part.len() as u64;
    for Note { kind, content } in notes {
        for (place, letter) in (*kind..).zip(FREE) {
            if (at..end).contains(&place) {
                part[(place - at) as usize] = *letter;
            }
        }
        for place in content.start.max(at)..content.end.min(end) {
            part[(place - at) as usize] = 0;
        }
    }
}

/// Reads the box that describes the file, and says where its content starts. It can come after the pictures.
fn index(file: &mut (impl Read + Seek)) -> io::Result<Option<(u64, Vec<u8>)>> {
    loop {
        let mut head = [0; 8];
        if let Err(error) = file.read_exact(&mut head) {
            return match error.kind() {
                io::ErrorKind::UnexpectedEof => Ok(None),
                _ => Err(error),
            };
        }
        let [a, b, c, d, kind @ ..] = head;
        let mut length = u64::from(u32::from_be_bytes([a, b, c, d]));
        let mut head_length = 8;
        if length == 1 {
            let mut long = [0; 8];
            file.read_exact(&mut long)?;
            length = u64::from_be_bytes(long);
            head_length = 16;
        }
        // 0 is for a box up to the end of the file.
        let content = length.checked_sub(head_length);
        if kind == *b"moov" {
            let start = file.stream_position()?;
            let mut index = Vec::new();
            let content = content.unwrap_or(MAX_INDEX).min(MAX_INDEX);
            file.take(content).read_to_end(&mut index)?;
            return Ok(Some((start, index)));
        }
        let Some(next) = content.and_then(|content| i64::try_from(content).ok()) else {
            return Ok(None);
        };
        file.seek(SeekFrom::Current(next))?;
    }
}

/// A phone writes the place into one of these, for the whole video or for a track. The index starts at `start`.
fn notes(start: u64, index: &[u8]) -> Vec<Note> {
    let mut notes = Vec::new();
    let mut add = |start: u64, one: &Atom| {
        if matches!(one.kind, b"udta" | b"meta") {
            let content = start + one.start as u64;
            notes.push(Note {
                kind: start + one.kind_at as u64,
                content: content..content + one.content.len() as u64,
            });
        }
    };
    for one in boxes(index) {
        add(start, &one);
        if one.kind == b"trak" {
            boxes(one.content).for_each(|inside| add(start + one.start as u64, &inside));
        }
    }
    notes
}

/// The size of the first track that has one. Sound has none.
fn shown_size(index: &[u8]) -> Option<(u32, u32)> {
    let mut tracks = boxes(index).filter(|one| one.kind == b"trak");
    tracks.find_map(|track| {
        let head = boxes(track.content)
            .find(|one| one.kind == b"tkhd")?
            .content;
        // The second version has longer times.
        let start = if *head.first()? == 1 { 52 } else { 40 };
        let number = |index: usize| {
            let at = start + index * 4;
            Some(u32::from_be_bytes(head.get(at..at + 4)?.try_into().ok()?))
        };
        // How the picture is turned comes first, and then its size, with 16 bits behind the point.
        let is_on_its_side = number(0)? == 0 && number(4)? == 0;
        let (width, height) = (number(9)? >> 16, number(10)? >> 16);
        let size = if is_on_its_side {
            (height, width)
        } else {
            (width, height)
        };
        (width > 0 && height > 0).then_some(size)
    })
}

/// A box, which Apple calls an atom.
struct Atom<'a> {
    kind_at: usize,
    kind: &'a [u8],
    /// Where its content starts.
    start: usize,
    content: &'a [u8],
}

fn boxes(bytes: &[u8]) -> impl Iterator<Item = Atom<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let rest = &bytes[at..];
        let short = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?);
        // A longer length comes after the type.
        let (length, head) = match short {
            1 => (u64::from_be_bytes(rest.get(8..16)?.try_into().ok()?), 16),
            _ => (u64::from(short), 8),
        };
        let one = rest.get(..usize::try_from(length).ok()?)?;
        let atom = Atom {
            kind_at: at + 4,
            kind: one.get(4..8)?,
            start: at + head,
            content: one.get(head..)?,
        };
        at += one.len();
        Some(atom)
    })
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    const ONE: u32 = 1 << 16;

    fn one(kind: &[u8], content: &[u8]) -> Vec<u8> {
        let length = (content.len() as u32 + 8).to_be_bytes();
        [&length[..], kind, content].concat()
    }

    /// A track of this size. `turn` is how much of its x and y goes to the x that people see.
    fn track(version: u8, turn: (u32, u32), size: (u32, u32)) -> Vec<u8> {
        let times = if version == 1 { 52 } else { 40 };
        let mut head = vec![0; times];
        head[0] = version;
        let (keeps, swaps) = turn;
        let numbers = [
            keeps,
            swaps,
            0,
            swaps,
            keeps,
            0,
            0,
            0,
            1 << 30,
            size.0 << 16,
            size.1 << 16,
        ];
        head.extend(numbers.iter().flat_map(|number| number.to_be_bytes()));
        one(b"trak", &[one(b"edts", b""), one(b"tkhd", &head)].concat())
    }

    fn size_in(file: &[u8]) -> Option<(u32, u32)> {
        describe(&mut Cursor::new(file)).unwrap().size
    }

    /// The same with a length of 64 bits.
    fn long(kind: &[u8], content: &[u8]) -> Vec<u8> {
        let length = (content.len() as u64 + 16).to_be_bytes();
        [&[0, 0, 0, 1][..], kind, &length, content].concat()
    }

    #[test]
    fn a_long_length_hides_nothing() {
        let index = |udta: &[u8], meta: &[u8]| {
            let head = track(0, (ONE, 0), (1920, 1080));
            let track = long(b"trak", &[&head[8..], meta].concat());
            one(b"moov", &[udta, &track, meta].concat())
        };
        let place = b"+48.1351+11.5820/";
        let mut file = index(&long(b"udta", place), &long(b"meta", place));
        let video = describe(&mut Cursor::new(&file)).unwrap();
        assert_eq!(video.size, Some((1920, 1080)));
        hide(&video.notes, 0, &mut file);
        let empty = long(b"free", &[0; 17]);
        assert_eq!(file, index(&empty, &empty));
    }

    #[test]
    fn the_place_goes_and_everything_else_stays_where_it_is() {
        let place = one(
            b"udta",
            &one(b"\xA9xyz", b"\0\x0F\x15\xC7+48.1351+11.5820/"),
        );
        let phone = one(
            b"meta",
            b"com.apple.quicktime.location.ISO6709 +48.1351+11.5820/",
        );
        let empty = |note: &[u8]| one(b"free", &vec![0; note.len() - 8]);
        let start = one(b"ftyp", b"mp42");
        let pictures = one(b"mdat", b"udta and meta are only bytes here");
        let head = one(b"mvhd", &[0; 100]);
        let with = |place: &[u8], phone: &[u8]| {
            let track = track(0, (ONE, 0), (1920, 1080));
            let track = one(b"trak", &[&track[8..], phone, place].concat());
            one(b"moov", &[&head[..], place, &track, phone].concat())
        };
        let (index, clean) = (with(&place, &phone), with(&empty(&place), &empty(&phone)));
        for (whole, expected) in [
            (
                [&start[..], &index, &pictures],
                [&start[..], &clean, &pictures],
            ),
            (
                [&start[..], &pictures, &index],
                [&start[..], &pictures, &clean],
            ),
        ] {
            let (whole, expected) = (whole.concat(), expected.concat());
            let video = describe(&mut Cursor::new(&whole)).unwrap();
            assert_eq!((video.size, video.notes.len()), (Some((1920, 1080)), 4));
            // However it is cut into parts on the way.
            for length in [1, 3, 64, whole.len()] {
                let mut sent = whole.clone();
                for (index, part) in sent.chunks_mut(length).enumerate() {
                    hide(&video.notes, (index * length) as u64, part);
                }
                assert_eq!(sent, expected, "{length}");
            }
        }
    }

    #[test]
    fn a_video_has_the_size_that_people_see() {
        let start = one(b"ftyp", b"mp42\0\0\0\0mp42isom");
        let pictures = one(b"mdat", &[7; 1000]);
        let sound = track(0, (ONE, 0), (0, 0));
        for version in [0, 1] {
            for (turn, size) in [((ONE, 0), (1920, 1080)), ((0, ONE), (1080, 1920))] {
                let picture = track(version, turn, (1920, 1080));
                let index = one(
                    b"moov",
                    &[one(b"mvhd", &[0; 100]), sound.clone(), picture].concat(),
                );
                assert_eq!(
                    size_in(&[&start[..], &index, &pictures].concat()),
                    Some(size)
                );
                assert_eq!(
                    size_in(&[&start[..], &pictures, &index].concat()),
                    Some(size)
                );
                // A file of more than 4 GB has longer lengths, and the last box can have none.
                let long = [&[0, 0, 0, 1][..], b"mdat", &24_u64.to_be_bytes(), &[7; 8]].concat();
                let last = [&[0; 4][..], &index[4..]].concat();
                assert_eq!(size_in(&[&start[..], &long, &last].concat()), Some(size));
            }
        }
    }

    #[test]
    fn a_video_that_says_nothing_about_its_size_is_no_problem() {
        let start = one(b"ftyp", b"mp42");
        let sound = one(b"moov", &track(0, (ONE, 0), (0, 0)));
        let whole = [&start[..], &sound].concat();
        for length in 0..=whole.len() {
            assert_eq!(size_in(&whole[..length]), None);
        }
        for broken in [
            &b"\0\0\0\x07moov"[..],
            b"\0\0\0\x01mdat\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF",
            b"\0\0\0\0mdat",
        ] {
            assert_eq!(size_in(broken), None);
        }
    }
}
