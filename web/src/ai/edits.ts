import { diffArrays } from "diff";
import { NAME } from "../people/names";

/** Replaces `removed`, which starts at `at`, with `added`. */
export interface Edit {
  at: number;
  removed: string;
  added: string;
}

/** The start of a link. Without `https://`, a missing space as in `works.It` looks the same as a domain. */
const LINK_START =
  /(?:https?:\/\/|www\.|(?<![\p{L}\p{N}@.-])(?:[\p{L}\p{N}-]+\.)+\p{L}[\p{L}\p{N}-]+(?=(?::\d+)?\/))/u;
const PARENTHESES = /\((?:[^\s()]|\([^\s()]*\))*\)/.source;
/** A link can have parentheses, but the last one of `(see https://example.com)` is not a part of it. */
const LINK_REST = new RegExp(
  `(?:${PARENTHESES}|[^\\s()])*(?:${PARENTHESES}|[^\\s.,;:!?()\\]}'"’”])`,
  "u",
);
const MENTION =
  /@[\p{L}\p{N}_](?:[\p{L}\p{N}_.-]*[\p{L}\p{N}_])?(?:@[\p{L}\p{M}\p{N}.-]*[\p{L}\p{M}\p{N}])?/u;
const HASHTAG = /#[\p{L}\p{N}_][\p{L}\p{N}\p{M}_]*/u;
/** What a network gives a meaning. A change of it is never shown as a change of a part of it. */
const SPECIAL = new RegExp(
  [LINK_START.source + LINK_REST.source, NAME.source, MENTION.source, HASHTAG.source].join("|"),
  "giu",
);
const NAMES = new RegExp(NAME, "gu");
const WORD = /[\p{L}\p{N}]/u;
/** Two long texts without anything in common take seconds. They are best shown as one edit anyway. */
const MAX_DIFF_MS = 300;

const segmenter = new Intl.Segmenter(undefined, { granularity: "word" });

/** The edits that turn `from` into `to`. A word is replaced as a whole, and so are links and the like. */
function changes(from: string, to: string): Edit[] {
  const edits: Edit[] = [];
  let at = 0;
  let isOpen = false;
  const parts = diffArrays(tokens(from), tokens(to), { timeout: MAX_DIFF_MS });
  if (!parts) {
    return [{ at: 0, removed: from, added: to }];
  }
  for (const { added, removed, value } of parts) {
    const text = value.join("");
    if (!added && !removed) {
      isOpen = false;
      at += text.length;
      continue;
    }
    if (!isOpen) {
      edits.push({ at, removed: "", added: "" });
      isOpen = true;
    }
    const edit = edits.at(-1) as Edit;
    if (added) {
      edit.added += text;
    } else {
      edit.removed += text;
      at += text.length;
    }
  }
  return edits;
}

/**
 * The same, for people to decide on: changes that belong together are one edit, so that nobody has to
 * accept half a sentence. Changes in different lines stay apart.
 */
export function corrections(from: string, to: string): Edit[] {
  let groups = changes(from, to).map((edit) => ({
    edit,
    size: Math.max(words(edit.removed), words(edit.added)),
  }));
  for (;;) {
    const merged: typeof groups = [];
    for (const { edit, size } of groups) {
      const last = merged.at(-1);
      const gap = last ? from.slice(end(last.edit), edit.at) : "\n";
      const gapSize = words(gap);
      // So little is left between them that they are one. But nobody should have to accept a new link to
      // get rid of the typo next to it, unless one of them only removes what the other one adds.
      const isOne =
        last &&
        gapSize < Math.max(1, Math.min(last.size, size)) &&
        !gap.includes("\n") &&
        (!(last.edit.removed + edit.added) ||
          !(last.edit.added + edit.removed) ||
          !(touchesSpecial(last.edit) || touchesSpecial(edit)));
      if (isOne) {
        const removed = last.edit.removed + gap + edit.removed;
        const added = last.edit.added + gap + edit.added;
        last.edit = { at: last.edit.at, removed, added };
        last.size += gapSize + size;
      } else {
        merged.push({ edit, size });
      }
    }
    if (merged.length === groups.length) {
      return merged.map(({ edit }) => withoutSharedSpace(edit));
    }
    // An edit that grew can now be one with another neighbour.
    groups = merged;
  }
}

/** Without the space that both sides have at the start or at the end, as in "everyday " and "every day ". */
function withoutSharedSpace(edit: Edit): Edit {
  const { at, removed, added } = edit;
  if (!(removed + added).trim()) {
    // Without the rest of the space, nobody could tell which line an edit of an indentation is about.
    return edit;
  }
  const isShared = (place: number) =>
    removed.at(place) === added.at(place) && !removed.at(place)?.trim();
  const shortest = Math.min(removed.length, added.length);
  let start = 0;
  while (start < shortest && isShared(start)) {
    start++;
  }
  let rest = 0;
  while (rest < shortest - start && isShared(-1 - rest)) {
    rest++;
  }
  return {
    at: at + start,
    removed: removed.slice(start, removed.length - rest),
    added: added.slice(start, added.length - rest),
  };
}

export function apply(text: string, edits: Edit[]): string {
  return edits.reduceRight(
    (text, edit) => text.slice(0, edit.at) + edit.added + text.slice(end(edit)),
    text,
  );
}

/** The edits that take these back, once they are applied. */
export function inverse(edits: Edit[]): Edit[] {
  let shift = 0;
  return edits.map(({ at, removed, added }) => {
    const edit = { at: at + shift, removed: added, added: removed };
    shift += added.length - removed.length;
    return edit;
  });
}

/** The same edits after `others` of the same text were made. */
export function shift(edits: Edit[], others: Edit[]): Edit[] {
  return edits.map((edit) => {
    const by = others
      .filter(({ at }) => at < edit.at)
      .reduce((sum, { removed, added }) => sum + added.length - removed.length, 0);
    return { ...edit, at: edit.at + by };
  });
}

/**
 * The same edits after the user changed their text. An edit is dropped if its words may be a part of
 * the change, or if the edit would change a part of a link or a name that is new. Call this for every
 * change: it takes all between the first and the last difference for one.
 */
export function follow(edits: Edit[], from: string, to: string): Edit[] {
  if (from === to) {
    return edits;
  }
  const shortest = Math.min(from.length, to.length);
  let start = 0;
  while (start < shortest && from[start] === to[start]) {
    start++;
  }
  let rest = 0;
  while (rest < shortest && from.at(-1 - rest) === to.at(-1 - rest)) {
    rest++;
  }
  // What is in both of them was there twice, or is now. Nobody can tell which of the two is the old one.
  const before = Math.min(start, shortest - rest);
  const after = to.length - Math.min(rest, shortest - start);
  const followed = edits.flatMap((edit) => {
    // Without a space between them, the change is a part of the same word.
    const canTouch = (next: string) => edit.removed && !next.trim();
    if (end(edit) < before || (end(edit) === before && canTouch(to.charAt(before)))) {
      return [edit];
    }
    const at = edit.at + to.length - from.length;
    if (at > after || (at === after && canTouch(to.charAt(after - 1)))) {
      return [{ ...edit, at }];
    }
    return [];
  });
  // Unlike a link, a name can have spaces.
  const names = [...to.matchAll(NAMES)].map(
    (match): Edit => ({ at: match.index, removed: match[0], added: "" }),
  );
  const isInName = (edit: Edit) =>
    names.some(
      (name) =>
        edit.at < end(name) && end(edit) > name.at && (edit.at > name.at || end(edit) < end(name)),
    );
  return followed.filter((edit) => isApartFromLinks(edit, to) && !isInName(edit));
}

/** Whether the edit changes no link, mention or hashtag around it. */
function isApartFromLinks(edit: Edit, text: string) {
  // They have no spaces.
  let start = edit.at;
  while (text.charAt(start - 1).trim()) {
    start--;
  }
  let last = end(edit);
  while (text.charAt(last).trim()) {
    last++;
  }
  const [before, after] = [text.slice(start, edit.at), text.slice(end(edit), last)];
  return [edit.removed, edit.added].every((words) => {
    const apart = [before, words, after].map(specials).filter(Boolean).join(" ");
    return specials(before + words + after) === apart;
  });
}

/** The words that an edit changes in a link, a mention or a hashtag. */
export function touchesSpecial({ removed, added }: Edit) {
  return specials(removed) !== specials(added);
}

function specials(text: string) {
  return (text.match(SPECIAL) ?? []).join(" ");
}

function end({ at, removed }: Edit) {
  return at + removed.length;
}

function words(text: string) {
  return tokens(text).filter((token) => WORD.test(token)).length;
}

function tokens(text: string): string[] {
  let at = 0;
  const tokens = [...text.matchAll(SPECIAL)].flatMap((match) => {
    const before = split(text.slice(at, match.index));
    at = match.index + match[0].length;
    return [...before, match[0]];
  });
  return tokens.concat(split(text.slice(at)));
}

/** Words, spaces and punctuation marks, one by one. */
function split(text: string): string[] {
  return Array.from(segmenter.segment(text), ({ segment }) => segment);
}
