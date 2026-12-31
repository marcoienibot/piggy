//! The address book. `@{Alice Rossi}` in a text stands for somebody whom the user has in there, because the same person
//! has another handle on each network, or none.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
#[cfg(target_arch = "wasm32")]
use tsify::Tsify;

use crate::catalog::CATALOG;
use crate::count::utf16_length;

/// In characters.
const MAX_NAME: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Person {
    pub name: String,
    /// What to write instead of the name, by [`network`]: a handle, or other words.
    #[cfg_attr(target_arch = "wasm32", tsify(type = "Record<string, string>"))]
    pub texts: BTreeMap<String, String>,
}

/// A text as a network gets it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Written {
    pub text: String,
    /// In the order of the text.
    pub people: Vec<Mention>,
}

/// Somebody whom a text names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Mention {
    /// Where the `@{…}` starts in the text of the user, as an offset into a JavaScript string (UTF-16).
    pub at: u32,
    /// How long it is there, in UTF-16.
    pub length: u32,
    /// As in the address book.
    pub name: String,
    /// What stands there instead.
    pub text: String,
}

/// The id of a network, which is the same for every service. The kinds of accounts that a service tells apart are one
/// network.
pub fn network(platform: &str) -> &str {
    match platform {
        "linkedin-page" => "linkedin",
        "instagram-standalone" => "instagram",
        "tiktok-business" => "tiktok",
        _ => {
            let mut known = CATALOG.iter().map(|rules| rules.platform);
            known
                .find(|known| known.aliases.contains(&platform))
                .map_or(platform, |known| known.id)
        }
    }
}

/// What tags somebody on a network, for example. `None` if a text cannot do that there, as far as Piggy knows.
pub fn example_tag(network: &str) -> Option<&'static str> {
    match network {
        "x" | "threads" | "instagram" | "tiktok" | "youtube" | "telegram" | "devto" => {
            Some("@alice")
        }
        "mastodon" => Some("@alice@mastodon.social"),
        "bluesky" => Some("@alice.bsky.social"),
        "discord" => Some("<@123456789012345678>"),
        _ => None,
    }
}

/// Whether somebody can be called this. What code has between such brackets is no name, such as `@{ a = 1 }`.
pub fn is_name(text: &str) -> bool {
    text.starts_with(char::is_alphanumeric)
        && !text.ends_with(char::is_whitespace)
        && !text.contains(|c: char| c.is_control() || "{}=".contains(c))
        && text.chars().count() <= MAX_NAME
}

/// Whether both are the same name.
pub fn is_same_name(name: &str, other: &str) -> bool {
    name.to_lowercase() == other.to_lowercase()
}

/// Puts what the address book has for the network in the place of each name. A name that is not in there stays as it is,
/// and [`crate::check`] says so.
pub fn write_out(text: &str, platform: &str, people: &[Person]) -> Written {
    let network = network(platform);
    let mut written = Written {
        text: String::new(),
        people: Vec::new(),
    };
    let mut at = 0;
    let mut offset = 0;
    for (start, name) in names(text) {
        let Some(person) = people.iter().find(|one| is_same_name(&one.name, name)) else {
            continue;
        };
        let before = &text[at..start];
        let mention = Mention {
            at: offset + utf16_length(before),
            length: utf16_length(name) + 3,
            name: person.name.clone(),
            text: person.texts.get(network).unwrap_or(&person.name).clone(),
        };
        written.text += before;
        written.text += &mention.text;
        at = start + name.len() + 3;
        offset = mention.at + mention.length;
        written.people.push(mention);
    }
    written.text += &text[at..];
    written
}

/// Each name in a text, with the place of its `@{`.
pub fn names(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.match_indices("@{").filter_map(|(at, start)| {
        let rest = &text[at + start.len()..];
        let name = &rest[..rest.find(['{', '}', '\n'])?];
        let is_closed = rest[name.len()..].starts_with('}');
        (is_closed && is_name(name)).then_some((at, name))
    })
}
