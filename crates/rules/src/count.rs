//! Character counting, the way each network does it.

use icu_normalizer::ComposingNormalizer;
use serde::Serialize;
use unicode_segmentation::UnicodeSegmentation;

use crate::bluesky;
use crate::links::{links, mention_servers, scheme_length};

/// How a (service, platform) pair measures text.
///
/// Source: <https://developers.buffer.com/guides/character-limits.md#how-buffer-counts-characters>
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(tsify::Tsify))]
#[serde(rename_all = "snake_case")]
pub enum Counting {
    /// UTF-16 code units, like `string.length` in JavaScript.
    Utf16,
    /// Unicode code points.
    CodePoints,
    /// UTF-16, and every link counts as 24.
    Linkedin,
    /// UTF-16, and every line break counts as 2.
    Instagram,
    /// UTF-16, links count as 23, and the server of an `@user@server.com` mention is free.
    Mastodon,
    /// As Mastodon does it itself: like `Mastodon`, with graphemes.
    MastodonGraphemes,
    /// Graphemes, and a link counts as its host plus up to 16 more characters.
    Bluesky,
    /// Graphemes after trimming, with links as short as [`crate::bluesky`] makes them.
    BlueskyShortened,
    /// X's weighted count: links are 23, emoji are 2, and so are most non-European letters.
    X,
}

/// How long a text is, and where it stops fitting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(tsify::Tsify))]
pub struct TextCount {
    pub used: u32,
    /// `None` when nobody told us the limit.
    pub limit: Option<u32>,
    /// Where the text goes over the limit, as an offset into a JavaScript string (UTF-16).
    /// It never splits an emoji, an accented letter or a link.
    pub overflow_at: Option<u32>,
}

pub fn count(mut text: &str, counting: Counting, limit: Option<u32>) -> TextCount {
    let mut used = 0;
    let mut at = 0;
    let mut offset = 0;
    if counting == Counting::BlueskyShortened {
        // Piggy trims the text before sending it. The editor still has the leading spaces.
        let rest = text.trim_start();
        offset = utf16_length(&text[..text.len() - rest.len()]);
        text = rest.trim_end();
    }
    let mut overflow_at = None;
    // A link can end in the middle of a character: X ends `a.co/1️⃣` after the 1. The text can only
    // be cut where a character starts.
    let mut starts = text.grapheme_indices(true).map(|(start, _)| start);
    let mut next_start = starts.next();
    let mut cut = 0;
    for (piece, cost) in pieces(text, counting) {
        while next_start.is_some_and(|start| start < at) {
            next_start = starts.next();
        }
        if next_start == Some(at) {
            cut = offset;
        }
        used += cost;
        if overflow_at.is_none() && limit.is_some_and(|limit| used > limit) {
            overflow_at = Some(cut);
        }
        at += piece.len();
        offset += utf16_length(piece);
    }
    TextCount {
        used,
        limit,
        overflow_at,
    }
}

/// Splits the text into parts that are counted as a whole, with what each one costs.
fn pieces(text: &str, counting: Counting) -> Vec<(&str, u32)> {
    let links = |bare_domains| links(text, bare_domains).into_iter();
    // Parts with a cost that does not depend on their length.
    let mut fixed: Vec<_> = match counting {
        Counting::Utf16 | Counting::CodePoints | Counting::Instagram => Vec::new(),
        Counting::Linkedin => links(false).map(|link| (link, 24)).collect(),
        Counting::X => links(true).map(|link| (link, 23)).collect(),
        Counting::Bluesky => links(false)
            .map(|link| (link.clone(), bluesky_link_cost(&text[link])))
            .collect(),
        Counting::BlueskyShortened => bluesky::links(text)
            .map(|(link, shown)| (link, grapheme_length(&shown)))
            .collect(),
        Counting::Mastodon | Counting::MastodonGraphemes => links(false)
            .map(|link| (link, 23))
            .chain(mention_servers(text).into_iter().map(|server| (server, 0)))
            .collect(),
    };
    fixed.sort_by_key(|(range, _)| range.start);

    let mut pieces = Vec::new();
    let mut at = 0;
    for (range, cost) in fixed {
        // A mention inside a link is part of the link.
        if range.start >= at {
            pieces.extend(graphemes(&text[at..range.start], counting));
            pieces.push((&text[range.clone()], cost));
            at = range.end;
        }
    }
    pieces.extend(graphemes(&text[at..], counting));
    pieces
}

fn graphemes(text: &str, counting: Counting) -> impl Iterator<Item = (&str, u32)> {
    text.graphemes(true).map(move |grapheme| {
        let cost = match counting {
            Counting::Instagram if grapheme.ends_with(['\n', '\r']) => 2,
            Counting::Utf16 | Counting::Linkedin | Counting::Instagram | Counting::Mastodon => {
                utf16_length(grapheme)
            }
            Counting::CodePoints => grapheme.chars().count() as u32,
            Counting::Bluesky | Counting::BlueskyShortened | Counting::MastodonGraphemes => 1,
            Counting::X => x_cost(grapheme),
        };
        (grapheme, cost)
    })
}

pub(crate) fn grapheme_length(text: &str) -> u32 {
    text.graphemes(true).count() as u32
}

/// The length in UTF-8, as the text is sent.
pub(crate) fn byte_length(text: &str, counting: Counting) -> u32 {
    let sent = match counting {
        Counting::BlueskyShortened => bluesky::rich_text(text.trim()).text.len(),
        _ => text.len(),
    };
    sent as u32
}

pub(crate) fn utf16_length(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

fn bluesky_link_cost(link: &str) -> u32 {
    let address = &link[scheme_length(link)..];
    let host = address.find(['/', '?', '#']).unwrap_or(address.len());
    grapheme_length(&address[..host]) + grapheme_length(&address[host..]).min(16)
}

/// Source: <https://docs.x.com/fundamentals/counting-characters>, and the ranges in
/// <https://github.com/twitter/twitter-text/blob/master/config/v3.json>.
///
/// Every emoji counts as 2 here, as X and Buffer document. The JavaScript version of twitter-text
/// (3.1.0), which Postiz uses, does not know the combinations added since 2019, such as 🧑‍💻 and
/// ❤️‍🔥. It counts them as 5, so Postiz can refuse a post that is up to 3 characters per such emoji
/// under the limit.
fn x_cost(grapheme: &str) -> u32 {
    let weight = |c: char| match c as u32 {
        0..=4351 | 8192..=8205 | 8208..=8223 | 8242..=8247 => 1,
        _ => 2,
    };
    if is_emoji_sequence(grapheme) {
        2
    } else {
        let grapheme = ComposingNormalizer::new_nfc().normalize(grapheme);
        grapheme.chars().map(weight).sum()
    }
}

/// An emoji made of several code points, such as a family, a flag or a keycap. An emoji made of
/// a single code point already weighs 2. A mark that a link left behind is not an emoji.
fn is_emoji_sequence(grapheme: &str) -> bool {
    let mut chars = grapheme.chars();
    chars
        .next()
        .is_some_and(|first| matches!(first, '\u{2010}'..='\u{FDFF}' | '\u{1F000}'.. | '©' | '®' | '0'..='9' | '#' | '*'))
        && chars.any(|c| {
            matches!(c,
                '\u{FE0F}' // emoji presentation
                | '\u{20E3}' // keycap
                | '\u{200D}' // zero-width joiner
                | '\u{1F3FB}'..='\u{1F3FF}' // skin tones
                | '\u{1F1E6}'..='\u{1F1FF}' // flag letters
                | '\u{E0020}'..='\u{E007F}' // flag tags
            )
        })
}
