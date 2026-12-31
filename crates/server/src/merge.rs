//! Three-way merges: what an edit changed since its base, applied to what the server has now.

use std::{
    ops::Range,
    time::{Duration, Instant},
};

use piggy_rules::names;
use similar::{Algorithm, DiffTag, capture_diff_slices_deadline};
use unicode_segmentation::UnicodeSegmentation;

use crate::{id::Id, post::Segment};

/// Past this, the comparison of two long and very different texts gets coarser, but stays correct.
const DIFF_TIME: Duration = Duration::from_millis(200);

/// Merges two texts word by word. `None` if both sides changed the same words.
pub fn text(base: &str, theirs: &str, mine: &str) -> Option<String> {
    if mine == base || mine == theirs {
        return Some(theirs.to_owned());
    }
    if theirs == base {
        return Some(mine.to_owned());
    }
    let (base, theirs, mine) = (words(base), words(theirs), words(mine));

    let mut hunks = changes(&base, &theirs);
    hunks.extend(changes(&base, &mine));
    hunks.sort_by_key(|hunk| (hunk.old.start, hunk.old.end));
    // The same change on both sides counts once.
    hunks.dedup();
    if hunks.windows(2).any(|pair| pair[0].clashes_with(&pair[1])) {
        return None;
    }

    let mut merged = String::new();
    let mut position = 0;
    for hunk in &hunks {
        merged.extend(base[position..hunk.old.start].iter().copied());
        merged.extend(hunk.new.iter().copied());
        position = hunk.old.end;
    }
    merged.extend(base[position..].iter().copied());
    Some(merged)
}

/// A name from the address book is one word. Half of one name and half of another one would be a third person.
fn words(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut at = 0;
    for (start, name) in names(text) {
        words.extend(text[at..start].split_word_bounds());
        at = start + name.len() + "@{}".len();
        words.push(&text[start..at]);
    }
    words.extend(text[at..].split_word_bounds());
    words
}

/// Words of the base, and what one side replaced them with.
#[derive(PartialEq)]
struct Hunk<'a> {
    old: Range<usize>,
    new: &'a [&'a str],
}

impl Hunk<'_> {
    /// `next` starts at the same word or later.
    fn clashes_with(&self, next: &Self) -> bool {
        // Two texts written at the same place could only be put in a random order.
        let both_add_words = self.adds_words() && next.adds_words();
        next.old.start < self.old.end || (next.old.start == self.old.end && both_add_words)
    }

    fn adds_words(&self) -> bool {
        self.new.len() > self.old.len()
    }
}

fn changes<'a>(old: &[&str], new: &'a [&'a str]) -> Vec<Hunk<'a>> {
    let deadline = Instant::now() + DIFF_TIME;
    capture_diff_slices_deadline(Algorithm::Myers, old, new, Some(deadline))
        .into_iter()
        .filter(|op| op.tag() != DiffTag::Equal)
        .map(|op| Hunk {
            old: op.old_range(),
            new: &new[op.new_range()],
        })
        .collect()
}

/// Merges the segments of a post. `merge_text` gets the id, base, their and my text of a segment that
/// both sides have.
pub fn segments(
    base: &[Segment],
    theirs: &[Segment],
    mine: &[Segment],
    mut merge_text: impl FnMut(Id, &str, &str, &str) -> String,
) -> Vec<Segment> {
    let ids = |segments: &[Segment]| -> Vec<Id> { segments.iter().map(|s| s.id).collect() };
    // What only one side has was added there, or removed on the other side. An edit wins over a removal.
    let keep = |id| match (find(theirs, id), find(mine, id)) {
        (Some(one), None) | (None, Some(one)) => find(base, id) != Some(one),
        _ => true,
    };
    let merged: Vec<Segment> = order(&ids(base), &ids(theirs), &ids(mine), keep)
        .into_iter()
        .filter_map(|id| match (find(theirs, id), find(mine, id)) {
            (Some(theirs), Some(mine)) => {
                let base = find(base, id);
                let base_text = base.map_or("", |base| &base.text);
                let base_media = base.map_or(&[][..], |base| &base.media_ids);
                Some(Segment {
                    id,
                    text: merge_text(id, base_text, &theirs.text, &mine.text),
                    media_ids: set(base_media, &theirs.media_ids, &mine.media_ids),
                })
            }
            (one, other) => one.or(other).cloned(),
        })
        .collect();
    if merged.is_empty() {
        // Each side removed what the other one kept.
        return theirs.to_vec();
    }
    merged
}

fn find(segments: &[Segment], id: Id) -> Option<&Segment> {
    segments.iter().find(|segment| segment.id == id)
}

/// Merges lists of ids that have nothing to edit: what one side removed is gone.
fn set(base: &[Id], theirs: &[Id], mine: &[Id]) -> Vec<Id> {
    let keep = |id| (theirs.contains(&id) && mine.contains(&id)) || !base.contains(&id);
    order(base, theirs, mine, keep)
}

/// The ids to keep, in their order, or in mine if I moved something.
fn order(base: &[Id], theirs: &[Id], mine: &[Id], keep: impl Fn(Id) -> bool) -> Vec<Id> {
    let in_base = mine.iter().filter(|id| base.contains(id));
    let in_mine = base.iter().filter(|id| mine.contains(id));
    let (first, second) = if in_base.eq(in_mine) {
        (theirs, mine)
    } else {
        (mine, theirs)
    };
    let mut merged: Vec<Id> = first.iter().copied().filter(|id| keep(*id)).collect();
    for (index, id) in second.iter().enumerate() {
        if keep(*id) && !merged.contains(id) {
            let position = second[..index]
                .iter()
                .rev()
                .find_map(|before| merged.iter().position(|id| id == before));
            merged.insert(position.map_or(0, |position| position + 1), *id);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_merged_word_by_word() {
        for (base, theirs, mine, merged) in [
            // Only one side changed something, or both did the same.
            ("One two", "One two", "One three", Some("One three")),
            ("One two", "One three", "One two", Some("One three")),
            ("One two", "One three", "One three", Some("One three")),
            ("", "One", "One", Some("One")),
            // Different words.
            ("One two three", "1 two three", "One two 3", Some("1 two 3")),
            (
                "This is teh",
                "This is the",
                "This is teh end",
                Some("This is the end"),
            ),
            ("One two three", "Two three", "One two", Some("Two")),
            ("a b c d e", "a c d e", "a b c d", Some("a c d")),
            ("a b", "a b\n\nc", "z a b", Some("z a b\n\nc")),
            ("大きい 犬", "大きい 猫", "小さい 犬", Some("小さい 猫")),
            ("Hi 👩‍👩‍👧!", "Hi 👩‍👩‍👧?", "Ho 👩‍👩‍👧!", Some("Ho 👩‍👩‍👧?")),
            (
                "Hi @{Alice Rossi}, hello",
                "Hi @{Alice Russo}, hello",
                "Hi @{Alice Rossi}, welcome",
                Some("Hi @{Alice Russo}, welcome"),
            ),
            // The same words, or the same place.
            ("Good day", "Good night", "Good evening", None),
            ("Good day", "Good", "Good evening", None),
            ("One", "One two", "One three", None),
            ("Big news", "Big announcement today", "Big news now", None),
            ("", "One", "Two", None),
            // This would be Bob Russo.
            ("@{Alice Rossi}", "@{Alice Russo}", "@{Bob Rossi}", None),
        ] {
            assert_eq!(
                text(base, theirs, mine).as_deref(),
                merged,
                "{base:?} {theirs:?} {mine:?}"
            );
        }
    }

    /// Both sides insert words of their own at random places and remove some old ones.
    #[test]
    fn a_merge_has_the_new_words_of_both_sides() {
        let mut state = 1_u32;
        let mut random = move |limit: usize| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as usize % limit
        };
        let base: Vec<String> = (0..30).map(|index| format!("w{index}")).collect();
        let mut merges = 0;
        for _ in 0..500 {
            let mut edit = |name: &str| {
                let mut words = base.clone();
                for index in 0..random(4) {
                    words.remove(random(words.len()));
                    words.insert(random(words.len()), format!("{name}{index}"));
                }
                words
            };
            let (theirs, mine) = (edit("theirs"), edit("mine"));
            if let Some(merged) = text(&base.join(" "), &theirs.join(" "), &mine.join(" ")) {
                merges += 1;
                let merged: Vec<&str> = merged.split_whitespace().collect();
                for word in theirs
                    .iter()
                    .chain(&mine)
                    .filter(|word| !base.contains(word))
                {
                    assert!(
                        merged.contains(&word.as_str()),
                        "{word} is not in {merged:?}"
                    );
                }
            }
        }
        assert!(merges > 100, "{merges}");
    }

    #[test]
    fn two_long_texts_without_a_common_word_do_not_take_long() {
        let words = |name: &str| {
            (0..15_000)
                .map(|i| format!("{name}{i} "))
                .collect::<String>()
        };
        let start = Instant::now();
        assert_eq!(text(&words("a"), &words("b"), &words("c")), None);
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    fn ids<const N: usize>() -> [Id; N] {
        std::array::from_fn(|_| Id::new())
    }

    fn segment(id: Id, text: &str, media_ids: &[Id]) -> Segment {
        Segment {
            id,
            text: text.into(),
            media_ids: media_ids.into(),
        }
    }

    fn merge(base: &[Segment], theirs: &[Segment], mine: &[Segment]) -> Vec<Segment> {
        segments(base, theirs, mine, |_, base, theirs, mine| {
            text(base, theirs, mine).unwrap()
        })
    }

    #[test]
    fn segments_added_moved_and_removed_on_both_sides() {
        let [a, b, c, x, y] = ids().map(|id| segment(id, "", &[]));
        let list =
            |segments: &[&Segment]| -> Vec<Segment> { segments.iter().copied().cloned().collect() };
        for (base, theirs, mine, merged) in [
            // Both add.
            (
                list(&[&a, &b]),
                list(&[&a, &x, &b]),
                list(&[&a, &b, &y]),
                list(&[&a, &x, &b, &y]),
            ),
            (
                list(&[&a]),
                list(&[&x, &a]),
                list(&[&a, &y]),
                list(&[&x, &a, &y]),
            ),
            // One moves, the other adds or removes.
            (
                list(&[&a, &b]),
                list(&[&b, &a]),
                list(&[&a, &b, &y]),
                list(&[&b, &y, &a]),
            ),
            (
                list(&[&a, &b, &c]),
                list(&[&a, &c]),
                list(&[&c, &b, &a]),
                list(&[&c, &a]),
            ),
            // Both move.
            (
                list(&[&a, &b, &c]),
                list(&[&b, &a, &c]),
                list(&[&a, &c, &b]),
                list(&[&a, &c, &b]),
            ),
            // Each removes the other one. Something has to stay.
            (list(&[&a, &b]), list(&[&a]), list(&[&b]), list(&[&a])),
        ] {
            assert_eq!(merge(&base, &theirs, &mine), merged);
        }
    }

    #[test]
    fn an_edit_wins_over_a_removal() {
        let [a, b, image] = ids();
        let base = [segment(a, "One", &[]), segment(b, "Two", &[])];
        let removed = [segment(a, "One", &[])];
        for edited in [segment(b, "Two!", &[]), segment(b, "Two", &[image])] {
            let edited = [segment(a, "One", &[]), edited];
            assert_eq!(merge(&base, &removed, &edited), edited);
            assert_eq!(merge(&base, &edited, &removed), edited);
        }
    }

    #[test]
    fn images_added_and_removed_on_both_sides() {
        let [a, old, kept, x, y] = ids();
        let merged = merge(
            &[segment(a, "", &[old, kept])],
            &[segment(a, "", &[kept, x])],
            &[segment(a, "", &[old, kept, y])],
        );
        assert_eq!(merged, [segment(a, "", &[kept, y, x])]);
    }
}
