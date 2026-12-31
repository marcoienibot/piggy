import { NAME } from "../people/names";
import type { Fit } from "./fit";

/** A post of the thread that a long text becomes. */
export interface Part {
  text: string;
  /** The white space that was after it. Nobody needs it, except to put the parts together again. */
  space: string;
}

/** How a text fits into the post at this place, counted from the one that is split. */
type Measure = (text: string, place: number) => Fit | undefined;

/** Space that keeps two words together, as in “10 €”. */
const NO_BREAK = /^[\u00A0\u2007\u202F\uFEFF]+$/;
/** The letters of languages that have no spaces between words, such as Chinese and Thai, and their punctuation. */
const NO_SPACES = String.raw`[\p{scx=Han}\p{scx=Hira}\p{scx=Kana}\p{scx=Thai}\p{scx=Lao}\p{scx=Khmer}\p{scx=Myanmar}\uFF00-\uFFEF]`;
/** A letter of a domain. Without spaces, a domain in such a language would start with the words before it. */
const LETTER = String.raw`(?!${NO_SPACES})[\p{L}\p{M}\p{N}_-]`;
/**
 * Links, mentions and hashtags, up to where a network can end them. They have no white space, except in a name from the
 * address book.
 */
const WHOLE = new RegExp(
  String.raw`${NAME.source}|(?:https?://|www\.|[@#＠＃]|(?<!${LETTER}|\.)(?:${LETTER})+(?:\.(?:${LETTER})+)+[/?#:])(?:${NAME.source}|[^\s<>"“”«»\u200B\u3000-\u3003\u3008-\u3011！（），：；？])*(?<![.,:;!?…])`,
  "giu",
);
/** Where a new post can start next to such a letter: not with a comma. */
const NEXT_WORD = new RegExp(
  String.raw`(?<=[^\s\p{Ps}\p{Pi}])(?=[\p{L}\p{N}\p{Ps}\p{Pi}])(?:(?<=${NO_SPACES})|(?=${NO_SPACES}))`,
  "uy",
);
/** The dot of “e.g.”, “J.”, “Dr.” or “1.” at the start of a line. It seldom ends a sentence. */
const ABBREVIATION = /(?:(?<![\p{L}\p{N}])(?:\p{L}|Dr|Mr|Mrs|Ms|Prof|St|vs)|^\s*\p{N}+)\.$/u;
const NAME_AT = new RegExp(NAME, "uy");
/** How much of the text after a cut to look at, to know whether a word or a sentence ends there. */
const AHEAD = 300;

const segmenter = (granularity: "grapheme" | "word" | "sentence") =>
  new Intl.Segmenter(undefined, { granularity });
const [graphemes, words, sentences] = [
  segmenter("grapheme"),
  segmenter("word"),
  segmenter("sentence"),
];

/**
 * Whether it makes sense to offer a split of a text that is too long. It is asked while the user types, so it does not
 * look for the cuts. `split` can still find none.
 */
export function canSplit(text: string, measure: Measure): boolean {
  const shorter = text.trimEnd();
  // A content warning, or space at the start, can leave no room for a letter.
  const [start = ""] = /^\s*\S/u.exec(text) ?? [];
  const isTooLong = (text: string) => measure(text, 0)?.isTooLong === true;
  return (shorter === text || isTooLong(shorter)) && !isTooLong(start);
}

/**
 * Cuts a text where a reader would, into parts that fit. `null` if there would be more than `max`, or if a link, a
 * mention or a hashtag does not fit into a post.
 */
export function split(text: string, measure: Measure, max: number): Part[] | null {
  const parts: Part[] = [];
  let guess = text.length;
  for (let at = 0; at < text.length; ) {
    const rest = text.slice(at);
    const measureHere = (part: string) => measure(part, parts.length);
    const room = roomIn(rest, guess, measureHere);
    const cut = room < rest.length ? cutIn(rest, room, measureHere) : room;
    const part = rest.slice(0, cut);
    if (!part.trim() || parts.length === max) {
      return null;
    }
    const [space = ""] = /^\s*/.exec(rest.slice(cut)) ?? [];
    parts.push({ text: part, space });
    at += cut + space.length;
    guess = 2 * room;
  }
  return parts;
}

/** How much of the text fits. Starts with a guess, because it takes long to count all of a long text each time. */
function roomIn(text: string, guess: number, measure: (text: string) => Fit | undefined): number {
  let room = afterName(text, Math.min(guess, text.length));
  let fit = measure(text.slice(0, room));
  while (!fit?.isTooLong && room < text.length) {
    room = afterName(text, Math.min(2 * room, text.length));
    fit = measure(text.slice(0, room));
  }
  // Each time, it fits for one more channel. If a network has a limit in bytes, nobody knows where that is.
  while (fit?.isTooLong && room > 0) {
    room = fit.overflowAt ?? Math.floor(0.9 * room);
    fit = measure(text.slice(0, room));
  }
  return room;
}

/** The end of the name that a place is in, else the place itself. A part of a name can count as more than all of it. */
function afterName(text: string, at: number): number {
  NAME_AT.lastIndex = Math.max(text.lastIndexOf("@{", at - 1), 0);
  // This moves it to the end of the name, or to 0.
  NAME_AT.test(text);
  return Math.max(at, NAME_AT.lastIndex);
}

/** The best cut that leaves a part that fits. 0 if there is none. */
function cutIn(text: string, room: number, measure: (text: string) => Fit | undefined): number {
  let cut = bestCut(text, room);
  // A link can count as more once something of it is missing.
  while (cut > 0 && measure(text.slice(0, cut))?.isTooLong) {
    cut = bestCut(text, cut - 1);
  }
  return cut;
}

/** The end of a paragraph, else of a line, else of a sentence, if that fills half of the room. Else that of a word. */
function bestCut(text: string, room: number): number {
  const near = text.slice(0, room + AHEAD);
  // Nothing in a link, a mention or a hashtag looks like the end of a word then.
  const hidden = near.replace(WHOLE, ({ length }) => "X".repeat(length));
  const isNextWord = (at: number) => {
    NEXT_WORD.lastIndex = at;
    return NEXT_WORD.test(hidden);
  };
  /** The last one of each kind in the room. */
  const last = { paragraph: 0, line: 0, sentence: 0, word: 0, noBreak: 0 };
  const add = (kind: keyof typeof last, at: number) => {
    if (at <= room) {
      last[kind] = Math.max(last[kind], at);
    }
  };
  for (const { index, 0: space } of hidden.matchAll(/(?<=\S)\s+/g)) {
    const breaks = space.split("\n").length - 1;
    const kind = NO_BREAK.test(space) ? "noBreak" : (["word", "line"] as const)[breaks];
    add(kind ?? "paragraph", index);
  }
  for (const { index, segment } of sentences.segment(hidden)) {
    const sentence = segment.trimEnd();
    const space = segment.slice(sentence.length);
    const end = index + sentence.length;
    const isEnd = space ? sentence && !NO_BREAK.test(space) : isNextWord(end);
    if (isEnd && !ABBREVIATION.test(sentence)) {
      add("sentence", end);
    }
  }
  for (const { index } of words.segment(hidden)) {
    if (isNextWord(index)) {
      add("word", index);
    }
  }
  const { paragraph, line, sentence, word, noBreak } = last;
  const best = [paragraph, line, sentence];
  return (
    best.find((cut) => cut >= room / 2) || Math.max(...best, word) || noBreak || cutWord(near, room)
  );
}

/** Cuts a single word that is longer than a post. A link, a mention or a hashtag in it stays whole. */
function cutWord(text: string, room: number): number {
  const cut = graphemes.segment(text).containing(room)?.index ?? 0;
  const whole = [...text.matchAll(WHOLE)].find(
    ({ index, 0: { length } }) => index < cut && cut < index + length,
  );
  return whole?.index ?? cut;
}
