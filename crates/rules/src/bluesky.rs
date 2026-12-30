//! The text of a post on Bluesky. A link, a mention or a hashtag is only one if the post says where it is, so
//! Piggy finds them, and makes the links shorter, like the app of Bluesky does:
//! <https://github.com/bluesky-social/bsky/blob/0903fac8cd88ed0cac4670015b4f1f76ce12034d/packages/sdk/src/rich-text/detection.ts>.
//!
//! Piggy finds some links that the app does not: after a quotation mark, right after a word in another script,
//! and with a hyphen in the domain. It also leaves the end of a sentence out of them more often.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::count::grapheme_length;
use crate::links::{is_ending, scheme_length};

/// What comes after the host stays as it is up to this length.
const SHORT_PATH: usize = 15;
/// How much is left of a longer one.
const CUT_PATH: usize = 13;
/// <https://github.com/bluesky-social/bsky/blob/0903fac8cd88ed0cac4670015b4f1f76ce12034d/lexicons/app/bsky/richtext/facet.json>
const MAX_TAG: u32 = 64;
const MAX_TAG_BYTES: usize = 640;

/// The text as it is sent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RichText {
    pub text: String,
    /// In the order of the text. They do not overlap.
    pub facets: Vec<Facet>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facet {
    /// In bytes.
    pub range: Range<usize>,
    pub target: Target,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// The whole address.
    Link(String),
    /// A handle. Nobody has checked whether there is an account with it.
    Mention(String),
    /// Without the first `#`.
    Tag(String),
}

pub fn rich_text(text: &str) -> RichText {
    let mut rich = RichText::default();
    let mut at = 0;
    for Found {
        range,
        target,
        shown,
    } in find(text)
    {
        rich.text += &text[at..range.start];
        let start = rich.text.len();
        rich.text += &shown;
        rich.facets.push(Facet {
            range: start..rich.text.len(),
            target,
        });
        at = range.end;
    }
    rich.text += &text[at..];
    rich
}

/// The byte range of each link, and what the post shows instead of it.
pub(crate) fn links(text: &str) -> impl Iterator<Item = (Range<usize>, String)> {
    let found = find(text).into_iter();
    let links = found.filter(|found| matches!(found.target, Target::Link(_)));
    links.map(|link| (link.range, link.shown))
}

struct Found {
    range: Range<usize>,
    target: Target,
    shown: String,
}

fn find(text: &str) -> Vec<Found> {
    let mut found = Vec::new();
    let mut previous = None;
    let mut at = 0;
    while let Some(next) = text[at..].chars().next() {
        let rest = &text[at..];
        let after_space = previous.is_none_or(char::is_whitespace);
        let is_start = after_space || previous.is_some_and(|c| "([{\"'“‘«".contains(c));
        let one = match next {
            '@' if is_start => mention(rest),
            '#' | '＃' if after_space => tag(rest),
            _ if scheme_length(rest) > 0 => {
                let is_glued = previous.is_some_and(|c: char| c.is_ascii_alphanumeric());
                (!is_glued).then(|| link(rest)).flatten()
            }
            _ if is_start => bare_link(rest),
            _ => None,
        };
        let length = match one {
            Some((length, target, shown)) => {
                let range = at..at + length;
                found.push(Found {
                    range,
                    target,
                    shown,
                });
                length
            }
            None => next.len_utf8(),
        };
        previous = text[at..at + length].chars().next_back();
        at += length;
    }
    found
}

/// How many bytes of the text belong to it, what it leads to, and what the post shows.
type One = (usize, Target, String);

fn link(text: &str) -> Option<One> {
    let link = address(text);
    let host = link.get(scheme_length(text)..)?;
    let is_real = host.starts_with(char::is_alphanumeric);
    is_real.then(|| (link.len(), Target::Link(link.into()), shorten(host)))
}

/// A link without `https://`. The app does not shorten these.
fn bare_link(text: &str) -> Option<One> {
    let domain = domain(text)?;
    if !domain.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let link = address(text);
    let link = match link.get(domain.len()..)?.as_bytes() {
        // Another script can follow without a space.
        [] | [b'/' | b'?' | b'#', ..] => link,
        [b':', port, ..] if port.is_ascii_digit() => link,
        [next, ..] if !next.is_ascii() => domain,
        // Such as the first part of an email address.
        _ => return None,
    };
    let target = Target::Link(format!("https://{link}"));
    Some((link.len(), target, link.into()))
}

fn mention(text: &str) -> Option<One> {
    let handle = domain(&text[1..])?;
    let length = 1 + handle.len();
    let target = Target::Mention(handle.to_ascii_lowercase());
    Some((length, target, text[..length].into()))
}

fn tag(text: &str) -> Option<One> {
    let sign = text.chars().next()?.len_utf8();
    let tag = &text[sign..];
    // It is an emoji with this.
    if tag.starts_with('\u{FE0F}') {
        return None;
    }
    let is_over = |c: char| {
        let is_invisible = matches!(
            c,
            '\u{AD}' | '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{20E2}'
        );
        c.is_whitespace() || is_invisible
    };
    let tag = tag.split(is_over).next()?.trim_end_matches(is_punctuation);
    let has_letter = tag.contains(|c: char| !c.is_numeric() && !is_punctuation(c));
    let fits = tag.len() <= MAX_TAG_BYTES && grapheme_length(tag) <= MAX_TAG;
    let length = sign + tag.len();
    (has_letter && fits).then(|| (length, Target::Tag(tag.into()), text[..length].into()))
}

/// The start of the text up to where an address ends, without the end of the sentence around it.
fn address(text: &str) -> &str {
    let is_over = |c: char| {
        let is_quote = matches!(c, '<' | '>' | '"' | '“' | '”' | '«' | '»');
        // Punctuation of Chinese and Japanese, where no space follows.
        let is_wide = matches!(c, '\u{3000}'..='\u{3003}' | '\u{3008}'..='\u{3011}')
            || matches!(c, '！' | '（' | '）' | '，' | '：' | '；' | '？');
        c.is_whitespace() || is_quote || is_wide || c == '\u{200B}'
    };
    let mut address = text.split(is_over).next().unwrap_or_default();
    let count = |bracket| address.matches(bracket).count();
    // `(https://example.com/a_(b))`
    let brackets = [('(', ')'), ('[', ']'), ('{', '}')];
    let mut unopened = brackets.map(|(open, close)| count(close).saturating_sub(count(open)));
    while let Some(last) = address.chars().next_back() {
        match brackets.iter().position(|(_, close)| *close == last) {
            Some(index) if unopened[index] > 0 => unopened[index] -= 1,
            None if ends_text(last) => {}
            _ => break,
        }
        address = &address[..address.len() - last.len_utf8()];
    }
    address
}

/// Whether it belongs to the text around an address if it is the last character: the end of a sentence, a quote, or a
/// sign for bold or slanted text.
fn ends_text(c: char) -> bool {
    matches!(
        c,
        '.' | ',' | ';' | ':' | '!' | '?' | '…' | '\'' | '’' | '‘' | '›' | '*' | '_' | '`'
    )
}

/// The longest start of the text that could be a domain, if it is one.
fn domain(text: &str) -> Option<&str> {
    let end = text.find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '-'));
    let domain = text[..end.unwrap_or(text.len())].trim_end_matches(['.', '-']);
    let is_label =
        |label: &str| !label.is_empty() && !label.starts_with('-') && !label.ends_with('-');
    let (_, ending) = domain.rsplit_once('.')?;
    (domain.split('.').all(is_label) && is_ending(ending)).then_some(domain)
}

/// Without `https://`, and without most of what comes after the host.
fn shorten(address: &str) -> String {
    let host = address.find(['/', '?', '#']).unwrap_or(address.len());
    let (host, path) = address.split_at(host);
    match path.grapheme_indices(true).nth(CUT_PATH) {
        _ if path == "/" => host.into(),
        Some((end, _)) if path.graphemes(true).nth(SHORT_PATH).is_some() => {
            format!("{host}{}...", &path[..end])
        }
        _ => address.into(),
    }
}

/// Like `\p{P}`, for what people write.
fn is_punctuation(c: char) -> bool {
    match c {
        '$' | '+' | '<' | '=' | '>' | '^' | '`' | '|' | '~' => false,
        '¡' | '§' | '«' | '¶' | '·' | '»' | '¿' | '・' => true,
        '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205E}' => true,
        '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301F}' => true,
        '！'..='＃' | '％'..='＊' | '，'..='／' | '：' | '；' | '？' | '＠' | '＿' => {
            true
        }
        '\u{FF5F}'..='\u{FF65}' => true,
        _ => c.is_ascii_punctuation(),
    }
}
