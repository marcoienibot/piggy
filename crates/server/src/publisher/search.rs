//! Finds out whether a post reached a service that gave no clear answer.

use std::collections::HashSet;

use crate::{
    delivery::Attempt,
    services::{Candidate, Found},
};

#[derive(Debug, PartialEq)]
pub enum Verdict {
    /// The id of the post at the service.
    Found(String),
    NotThere,
    /// Only the user can tell. Why that is so follows the name of the service.
    Unsure(&'static str),
}

const SIMILAR: &str =
    "has a post with this text or at this time, but Piggy cannot tell whether it is this one.";
const TOO_MANY: &str = "has so many posts that Piggy cannot tell whether this one is there.";

/// Whether one of the posts is this one. `claimed` are the posts that belong to other deliveries.
pub fn judge(attempt: &Attempt, found: &Found, claimed: &HashSet<String>) -> Verdict {
    let segments = &attempt.content.segments;
    let text = segments.first().map_or("", |segment| &segment.text);
    let posts = found.posts.iter();
    let posts: Vec<&Candidate> = posts.filter(|post| !claimed.contains(&post.id)).collect();
    // Only the first text of a thread is known, and images do not tell posts apart. Taking the post of
    // somebody else for this one could end with deleting it.
    let mut exact = posts.iter().filter(|post| {
        post.same_time && !text.trim().is_empty() && words(&post.text).eq(words(text))
    });
    if let (Some(post), None, 1) = (exact.next(), exact.next(), segments.len()) {
        return Verdict::Found(post.id.clone());
    }
    // The services can shorten links, and the user can move a post to another time.
    let is_like =
        |post: &&Candidate| post.same_time || without_links(&post.text).eq(without_links(text));
    if posts.iter().any(is_like) {
        Verdict::Unsure(SIMILAR)
    } else if found.is_all {
        Verdict::NotThere
    } else {
        Verdict::Unsure(TOO_MANY)
    }
}

/// The characters without white space, which the services move.
fn words(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter(|character| !character.is_whitespace())
}

fn without_links(text: &str) -> impl Iterator<Item = char> {
    let words = text.split_whitespace();
    words
        .filter(|word| !word.contains("://"))
        .flat_map(str::chars)
}

#[cfg(test)]
mod tests {
    use serde_json::Map;

    use super::*;
    use crate::{
        delivery::{Content, Segment},
        id::Id,
    };

    fn candidate(id: &str, text: &str, same_time: bool) -> Candidate {
        Candidate {
            id: id.into(),
            text: text.into(),
            same_time,
        }
    }

    fn judge_text(text: &str, posts: &[Candidate], is_all: bool) -> Verdict {
        judge_thread(&[text], posts, is_all)
    }

    /// `claimed` belongs to another delivery.
    fn judge_thread(texts: &[&str], posts: &[Candidate], is_all: bool) -> Verdict {
        let segments = texts.iter().map(|text| Segment {
            id: Id::new(),
            text: (*text).into(),
            media: Vec::new(),
        });
        let attempt = Attempt {
            content: Content {
                segments: segments.collect(),
                settings: Map::new(),
            },
            reminder: false,
            due_at: None,
            submitted_at: 0,
        };
        let posts = posts.to_vec();
        let claimed = HashSet::from(["claimed".to_owned()]);
        judge(&attempt, &Found { posts, is_all }, &claimed)
    }

    #[test]
    fn a_post_is_found_by_its_text_and_time() {
        let sent = "Look:\n\nhttps://example.com/a/long/link now";
        let same = candidate("1", "Look: https://example.com/a/long/link now ", true);
        let shortened = candidate("2", "Look: https://buff.ly/abc now", true);
        let other = candidate("3", "Bye", false);
        let found = || Verdict::Found("1".into());
        for (posts, verdict) in [
            (vec![], Verdict::NotThere),
            (vec![same.clone()], found()),
            (vec![same.clone(), other.clone()], found()),
            // The one with the other link is another post.
            (vec![shortened.clone(), same.clone()], found()),
            (vec![other], Verdict::NotThere),
            (vec![candidate("claimed", sent, true)], Verdict::NotThere),
            // Each of these could be the post.
            (vec![shortened], Verdict::Unsure(SIMILAR)),
            (vec![candidate("3", "Bye", true)], Verdict::Unsure(SIMILAR)),
            (vec![candidate("3", sent, false)], Verdict::Unsure(SIMILAR)),
            (vec![same.clone(), same], Verdict::Unsure(SIMILAR)),
        ] {
            assert_eq!(judge_text(sent, &posts, true), verdict, "{posts:?}");
        }
    }

    #[test]
    fn a_post_can_be_among_those_that_are_not_listed() {
        let other = candidate("1", "Bye", false);
        assert_eq!(judge_text("Hello", &[], false), Verdict::Unsure(TOO_MANY));
        assert_eq!(
            judge_text("Hello", &[other], false),
            Verdict::Unsure(TOO_MANY)
        );
        let same = candidate("1", "Hello", true);
        assert_eq!(
            judge_text("Hello", &[same], false),
            Verdict::Found("1".into())
        );
    }

    #[test]
    fn a_thread_can_have_the_same_beginning_as_another_one() {
        let same = [candidate("1", "Hello", true)];
        assert_eq!(
            judge_thread(&["Hello", "More"], &same, true),
            Verdict::Unsure(SIMILAR)
        );
        assert_eq!(
            judge_thread(&["Hello", "More"], &[], true),
            Verdict::NotThere
        );
    }

    #[test]
    fn little_text_does_not_tell_posts_apart() {
        let link = [candidate("1", "https://example.com/b", true)];
        assert_eq!(
            judge_text("https://example.com/a", &link, true),
            Verdict::Unsure(SIMILAR)
        );
        // Only images.
        let blank = [candidate("1", "", true)];
        assert_eq!(judge_text(" ", &blank, true), Verdict::Unsure(SIMILAR));
    }
}
