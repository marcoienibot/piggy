//! Finds out whether a post reached a service that gave no clear answer.

use std::collections::HashSet;

use crate::{
    delivery::Attempt,
    services::{
        Candidate, Found, Look,
        direct::{Part, Posts, words},
    },
};

#[derive(Debug, PartialEq)]
pub enum Verdict {
    /// The id of the post at the service.
    Found(String),
    NotThere,
    /// Only the user can tell. Why that is so follows the name of the service.
    Unsure(&'static str),
    /// Another version of the post is there, at this address.
    Other(String),
}

const SIMILAR: &str =
    "has a post with this text or at this time, but Piggy cannot tell whether it is this one.";
const TOO_MANY: &str = "has so many posts that Piggy cannot tell whether this one is there.";
const NO_LOOK: &str = "does not let Piggy look for posts, and this one may be there already.";

impl Look {
    /// What became of an attempt of which `parts` are certainly out, or of its rival if that one is there. Returns the
    /// posts of the thread after them that are out too, and whether the next one is there. `claimed` are the posts that
    /// belong to other deliveries, and `has_twin` if one more can be from another one, see
    /// [`crate::delivery::has_twin`].
    pub fn judge(
        &self,
        attempt: &Attempt,
        parts: &[String],
        claimed: &HashSet<String>,
        has_twin: bool,
    ) -> (Vec<Part>, Verdict) {
        match self {
            Self::Held(found) => (Vec::new(), judge(attempt, found, claimed, has_twin)),
            Self::Out(posts) => follow(attempt, parts, posts, claimed, has_twin),
            Self::Keyed(out) | Self::Rival(out) => {
                let more = out.iter().skip(parts.len()).cloned();
                (more.collect(), Verdict::NotThere)
            }
            Self::Gone => (Vec::new(), Verdict::NotThere),
            Self::Other(url) => (Vec::new(), Verdict::Other(url.clone())),
            Self::Unsure(reason) => (Vec::new(), Verdict::Unsure(reason)),
            Self::Never => (Vec::new(), Verdict::Unsure(NO_LOOK)),
        }
    }
}

/// A network knows every post of a thread. So each one is judged on its own, among the answers to the one before.
fn follow(
    attempt: &Attempt,
    parts: &[String],
    posts: &Posts,
    claimed: &HashSet<String>,
    has_twin: bool,
) -> (Vec<Part>, Verdict) {
    let mut before = parts.last().cloned();
    let mut out = Vec::new();
    for segment in attempt.content.segments.iter().skip(parts.len()) {
        let answers = posts.posts.iter().filter(|post| post.reply_to == before);
        let candidates = answers.filter_map(|post| {
            let fits = post.fits(&attempt.content, segment);
            // The user can have connected the account with another application in the meantime.
            let may_be_own =
                post.is_own || (fits && post.has_text(&segment.text) && post.same_time);
            may_be_own.then(|| Candidate {
                id: post.part.id.clone(),
                text: post.text.clone(),
                same_time: post.same_time,
                fits: fits && post.is_own,
            })
        });
        let found = Found {
            posts: candidates.collect(),
            is_all: posts.is_all,
        };
        // An answer to a post that is certainly from this thread is from it too.
        let is_enough = before.is_some() || !has_twin;
        let verdict = judge_text(&segment.text, is_enough, &found, claimed);
        let Verdict::Found(id) = &verdict else {
            return (out, verdict);
        };
        let post = posts.posts.iter().find(|post| post.part.id == *id);
        out.extend(post.map(|post| post.part.clone()));
        before = Some(id.clone());
    }
    (out, Verdict::NotThere)
}

/// Whether one of the posts is this one.
fn judge(attempt: &Attempt, found: &Found, claimed: &HashSet<String>, has_twin: bool) -> Verdict {
    let segments = &attempt.content.segments;
    let text = segments.first().map_or("", |segment| &segment.text);
    let is_enough = segments.len() == 1 && !has_twin;
    judge_text(text, is_enough, found, claimed)
}

/// `is_enough` if no other post that Piggy knows of has this text at this time.
fn judge_text(text: &str, is_enough: bool, found: &Found, claimed: &HashSet<String>) -> Verdict {
    let posts = found.posts.iter();
    let posts: Vec<&Candidate> = posts.filter(|post| !claimed.contains(&post.id)).collect();
    // Only the first text of a thread is known, and images do not tell posts apart. Taking the post of
    // somebody else for this one could end with deleting it.
    let mut exact = posts.iter().filter(|post| {
        let is_same = words(&post.text).eq(words(text));
        post.same_time && post.fits && !text.trim().is_empty() && is_same
    });
    if let (Some(post), None, true) = (exact.next(), exact.next(), is_enough) {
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
            fits: true,
        }
    }

    fn judge_text(text: &str, posts: &[Candidate], is_all: bool) -> Verdict {
        judge_thread(&[text], posts, is_all)
    }

    fn judge_thread(texts: &[&str], posts: &[Candidate], is_all: bool) -> Verdict {
        judge_with(texts, posts, is_all, false)
    }

    /// `claimed` belongs to another delivery.
    fn judge_with(texts: &[&str], posts: &[Candidate], is_all: bool, has_twin: bool) -> Verdict {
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
            key: None,
            draft: None,
            was_looked_for: false,
        };
        let posts = posts.to_vec();
        let claimed = HashSet::from(["claimed".to_owned()]);
        judge(&attempt, &Found { posts, is_all }, &claimed, has_twin)
    }

    #[test]
    fn a_post_is_found_by_its_text_and_time() {
        let sent = "Look:\n\nhttps://example.com/a/long/link now";
        let same = candidate("1", "Look: https://example.com/a/long/link now ", true);
        let shortened = candidate("2", "Look: https://buff.ly/abc now", true);
        let other = candidate("3", "Bye", false);
        let other_files = Candidate {
            fits: false,
            ..same.clone()
        };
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
            (vec![other_files], Verdict::Unsure(SIMILAR)),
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
    fn a_post_can_be_from_another_delivery_with_the_same_text() {
        let same = [candidate("1", "Hello", true)];
        let claimed = [candidate("claimed", "Hello", true)];
        for (posts, verdict) in [
            (&same[..], Verdict::Unsure(SIMILAR)),
            (&claimed[..], Verdict::NotThere),
            (&[], Verdict::NotThere),
        ] {
            assert_eq!(judge_with(&["Hello"], posts, true, true), verdict);
        }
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
