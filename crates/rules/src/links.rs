//! Finds the links and mentions that some networks count differently.
//!
//! Links follow the rules of X's own library, twitter-text, because X is the only network that
//! publishes them: <https://github.com/twitter/twitter-text/blob/master/js/src/regexp/extractUrl.js>.
//! Mastodon uses the same library. Buffer does not say how it finds links on the other networks.
//!
//! Some rare differences from twitter-text are left alone. It ends a `t.co` link after its code,
//! refuses domain labels over 63 characters and links over 4,096, sees only `bar.example.com` in
//! `foo_bar.example.com`, knows the capitals of endings such as `.рф`, and leaves out the first
//! letter of `élysée.fr` at the start of a text.

use std::ops::Range;
use std::sync::LazyLock;

/// `example.com` is a link only if `com` is in the list of X, which is in byte order.
static TLDS: LazyLock<Vec<&str>> =
    LazyLock::new(|| include_str!("tlds.txt").lines().skip(1).collect());

/// The byte range of each link. `bare_domains` also finds links without `https://`.
pub fn links(text: &str, bare_domains: bool) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut previous = ' ';
    let mut at = 0;
    while let Some(next) = text[at..].chars().next() {
        let length = if previous.is_ascii_alphanumeric() || "@＠$#＃".contains(previous) {
            None
        } else {
            let glued = is_latin_accent(previous) || "-_./".contains(previous);
            link_length(&text[at..], bare_domains && !glued)
        };
        if let Some(length) = length {
            found.push(at..at + length);
        }
        let end = at + length.unwrap_or(next.len_utf8());
        previous = text[at..end].chars().next_back().unwrap_or(next);
        at = end;
    }
    found
}

/// The length of `https://` or `http://`, or 0.
pub fn scheme_length(text: &str) -> usize {
    ["https://", "http://"]
        .iter()
        .find(|scheme| {
            text.get(..scheme.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
        })
        .map_or(0, |scheme| scheme.len())
}

fn link_length(text: &str, bare_domain: bool) -> Option<usize> {
    let scheme = scheme_length(text);
    if scheme == 0 && !bare_domain {
        return None;
    }
    let host = scheme + host_length(&text[scheme..], scheme > 0)?;
    let port = host + port_length(&text[host..]);
    let path = port + path_length(&text[port..]);
    if scheme == 0 && path == port {
        // X only sees a port or a query without a scheme if there is a path.
        return Some(host);
    }
    Some(path + query_length(&text[path..]))
}

/// The longest prefix that is a domain with a known ending. Only a link with a scheme can use
/// letters outside Latin, because `見てexample.com` has no space before the link.
fn host_length(text: &str, any_script: bool) -> Option<usize> {
    let mut found = None;
    let mut start = 0;
    let mut previous_label = "";
    loop {
        let label = prefix(&text[start..], |c| {
            c == '-'
                || c == '_'
                || c.is_ascii_alphanumeric()
                || is_latin_accent(c)
                || (any_script && !c.is_ascii() && !c.is_whitespace())
        });
        // Without a scheme, the ending can still be in another script.
        if !previous_label.is_empty()
            && !previous_label.contains('_')
            && let Some(ending) = ending(&text[start..])
        {
            found = Some(start + ending.len());
        }
        start += label.len();
        if label.is_empty()
            || label.starts_with(['-', '_'])
            || label.ends_with(['-', '_'])
            || !text[start..].starts_with('.')
        {
            return found;
        }
        start += 1;
        previous_label = label;
    }
}

/// The longest known ending at the start of the text. It can be followed by other letters, because
/// `https://example.comはこちら` has no space after the link, but not by ASCII ones.
fn ending(text: &str) -> Option<&str> {
    // `.café` is not `.cafe`, even if its accent is a separate character.
    let is_over = |ending: &&str| {
        !text[ending.len()..].starts_with(|c: char| {
            c.is_ascii_alphanumeric() || matches!(c, '@' | '+' | '-' | '\u{300}'..='\u{36F}')
        })
    };
    let ascii = prefix(text, |c| c == '-' || c.is_ascii_alphanumeric());
    if ascii
        .get(..4)
        .is_some_and(|start| start.eq_ignore_ascii_case("xn--"))
    {
        return Some(ascii).filter(is_over);
    }
    // No ending in the list is longer than 24 characters.
    text.char_indices()
        .take(24)
        .take_while(|(_, c)| *c != '.')
        .map(|(at, c)| &text[..at + c.len_utf8()])
        .filter(is_over)
        .filter(|ending| is_ending(ending))
        .last()
}

/// Whether domains can end with this, such as `com`.
pub fn is_ending(text: &str) -> bool {
    TLDS.binary_search(&&*text.to_ascii_lowercase()).is_ok()
}

fn port_length(text: &str) -> usize {
    let digits = text
        .strip_prefix(':')
        .map_or("", |port| prefix(port, |c| c.is_ascii_digit()));
    if digits.is_empty() {
        0
    } else {
        1 + digits.len()
    }
}

fn path_length(text: &str) -> usize {
    if !text.starts_with('/') {
        return 0;
    }
    let is_letter = |c: char| {
        c.is_ascii_alphanumeric() || is_latin_accent(c) || ('\u{400}'..='\u{4FF}').contains(&c)
    };
    let is_path = |c: char| is_letter(c) || "!*';:=+,.$/%#[]-–_~@|&".contains(c);
    let mut end = 1;
    let mut at = 1;
    while let Some(c) = text[at..].chars().next() {
        if c == '(' {
            // `(a_(b))` belongs to the link only if every bracket is closed. It ends the link only
            // if it is right after a character that could end it too.
            let Some(length) = brackets_length(&text[at..], is_path) else {
                break;
            };
            if at == end {
                end += length;
            }
            at += length;
        } else if is_path(c) {
            at += c.len_utf8();
            if is_letter(c) || "+-=_#/".contains(c) {
                end = at;
            }
        } else {
            break;
        }
    }
    end
}

/// The length of `(a)` or `(a(b)c)`. X does not go deeper, which also keeps this fast.
fn brackets_length(text: &str, is_path: impl Fn(char) -> bool) -> Option<usize> {
    let mut opened = 0;
    let mut closed = 0;
    let mut previous = ' ';
    for (at, c) in text.char_indices() {
        match c {
            '(' if opened < 2 => opened += 1,
            ')' if previous != '(' => closed += 1,
            c if is_path(c) => {}
            _ => return None,
        }
        if opened == closed {
            return Some(at + 1);
        }
        previous = c;
    }
    None
}

fn query_length(text: &str) -> usize {
    if !text.starts_with('?') {
        return 0;
    }
    prefix(text, |c| {
        c.is_ascii_alphanumeric() || "!?*'@();:&=+$/%#[]-_.,~|".contains(c)
    })
    .trim_end_matches(|c: char| !(c.is_ascii_alphanumeric() || "-_&=#/".contains(c)))
    .len()
}

/// The start of the text up to where an address ends, without the end of the sentence around it. `before` is the last
/// character before the text.
pub fn address(before: Option<char>, text: &str) -> &str {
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
    // `https://example.com/a_` can end with a `_`. But a domain cannot, and `_https://example.com/a_` is slanted.
    let has_path = address[scheme_length(address)..].contains(['/', '?', '#']);
    if has_path && before != Some('_') {
        let signs = prefix(&text[address.len()..], |c| c == '_');
        return &text[..address.len() + signs.len()];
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

/// The `@server.com` part of each `@user@server.com`.
pub fn mention_servers(text: &str) -> Vec<Range<usize>> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
    let mut found = Vec::new();
    for (at, _) in text.match_indices('@') {
        let previous = text[..at].chars().next_back();
        if previous.is_some_and(|c| c.is_alphanumeric() || "_/=".contains(c)) {
            continue;
        }
        let user = prefix(&text[at + 1..], is_name);
        let start = at + 1 + user.len();
        let Some(rest) = text[start..].strip_prefix('@') else {
            continue;
        };
        let server = prefix(rest, is_name).trim_end_matches(['.', '-']);
        if !user.is_empty() && !server.is_empty() {
            found.push(start..start + 1 + server.len());
        }
    }
    found
}

fn is_latin_accent(c: char) -> bool {
    matches!(c, '\u{C0}'..='\u{24F}' | '\u{300}'..='\u{36F}' | '\u{1E00}'..='\u{1EFF}')
        && !matches!(c, '×' | '÷')
}

fn prefix(text: &str, matches: impl Fn(char) -> bool) -> &str {
    &text[..text.find(|c| !matches(c)).unwrap_or(text.len())]
}
