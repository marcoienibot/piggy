// @vitest-environment node
import * as rules from "piggy-rules";
import { expect, test } from "vitest";
import { named } from "../channels/useChannels";
import { withPeople } from "../people/people";
import { measure, targetFor } from "../publish/check";
import { channelLike } from "../publish/testing";
import type { Channel, Person, Post, Segment } from "../sync/db";
import { storedImage } from "../testing";
import { canSplit, split } from "./split";

const MASTODON = channelLike({ service: "direct", platform: "mastodon" });
const BLUESKY = channelLike({ service: "direct", platform: "bluesky" });
const TELEGRAM = channelLike({ service: "direct", platform: "telegram" });
const X = channelLike({});
/** It only counts characters. */
const LINKEDIN = channelLike({ service: "postiz", platform: "linkedin" });

const segment = (text: string, ...media_ids: string[]): Segment => ({ id: "", text, media_ids });
const media = new Map([["image", storedImage()]]);

/** Measures the parts of the first post of a thread, as the page does. `limit` stands for a small network. */
function measureFor(
  channels: Channel[],
  { files = [] as string[], settings = {}, people = [] as Person[] } = {},
) {
  const postRules = withPeople(rules, people);
  const targets = channels.map((channel, index) => {
    const variants = { [index]: { segments: null, settings, reminder: null } };
    const post: Post = { segments: [], copies: [], deleted_at: null, channels: [], variants };
    return targetFor(postRules, named(String(index), channel), post, media);
  });
  return (text: string, place: number) =>
    measure(postRules, targets, media, [
      ...(place > 0 ? [segment("")] : []),
      segment(text, ...(place === 0 ? files : [])),
    ]).at(-1);
}

const limit = (text_limit: number) => measureFor([{ ...LINKEDIN, text_limit }]);

const textsOf = (parts: ReturnType<typeof split>) => parts?.map(({ text }) => text);

test("cuts between paragraphs, else between lines, sentences or words", () => {
  for (const [room, text, ...parts] of [
    [16, "One two.\n\nThree four. Five", "One two.", "Three four. Five"],
    [20, "One two.\n\nThree\n\nFour five six", "One two.\n\nThree", "Four five six"],
    [20, "One two three\nfour. Five six", "One two three", "four. Five six"],
    [20, "One two three. Four five six", "One two three.", "Four five six"],
    [20, "One two three four five six", "One two three four", "five six"],
    // The end of a sentence is better than that of a paragraph far above it, but a word is not.
    [30, "One two.\n\nThree four. Five six seven", "One two.\n\nThree four.", "Five six seven"],
    [30, "One two.\n\nThree four five six seven", "One two.\n\nThree four five six", "seven"],
    // The space at a cut is gone, however much there is. The rest stays.
    [10, "  One  two \n\n \n  three  ", "  One  two", "three  "],
    [10, "One two\r\n\r\nthree", "One two", "three"],
    [10, "One two th   \n    ", "One two th"],
  ] as [number, string, ...string[]][]) {
    expect(textsOf(split(text, limit(room), 100)), text).toEqual(parts);
  }
});

test("a dot does not always end a sentence", () => {
  for (const [room, text, ...parts] of [
    [
      34,
      "We met all of them. We like e.g. Paris a lot",
      "We met all of them.",
      "We like e.g. Paris a lot",
    ],
    [30, "We met all of them. With Dr. Smith-Jones", "We met all of them.", "With Dr. Smith-Jones"],
    [26, "Our list of things.\n1. Strawberries", "Our list of things.", "1. Strawberries"],
    [30, "It costs 1.5 million. Or more than that", "It costs 1.5 million.", "Or more than that"],
  ] as [number, string, ...string[]][]) {
    expect(textsOf(split(text, limit(room), 100)), text).toEqual(parts);
  }
});

test("a link, a mention or a hashtag can start or end a sentence", () => {
  for (const [room, text, ...parts] of [
    [30, "It is all at https://a.example. And more", "It is all at https://a.example.", "And more"],
    [30, "We did it all by hand. #bread #baking", "We did it all by hand.", "#bread #baking"],
    [30, "Ask our baker @anna! There is more", "Ask our baker @anna!", "There is more"],
  ] as [number, string, ...string[]][]) {
    expect(textsOf(split(text, limit(room + 1), 100)), text).toEqual(parts);
  }
});

test("cuts languages without spaces between words too", () => {
  for (const [room, text, ...parts] of [
    [12, "今天天气很好。我们去公园散步吧。", "今天天气很好。", "我们去公园散步吧。"],
    // Not in 公园, and not before a comma.
    [7, "我们明天去公园，然后回家", "我们明天去", "公园，然后回家"],
    [11, "สวัสดีครับผมชื่อสมชาย", "สวัสดีครับ", "ผมชื่อสมชาย"],
    [12, "見て「とても長い文章」です", "見て「とても長い文章」", "です"],
    // A hashtag has no space in it, and neither has a link.
    [12, "これは #日本語の長いタグ です", "これは", "#日本語の長いタグ です"],
    [24, "見てね、https://a.example/日本語。よい", "見てね、", "https://a.example/日本語。よい"],
    [
      24,
      "見てね、a.example?q=日本語のタグです。よい",
      "見てね、",
      "a.example?q=日本語のタグです。よい",
    ],
    [23, "見てね、a.example:80/日本語のタグ。よい", "見てね、", "a.example:80/日本語のタグ。よい"],
    [16, "見てexample.com/abcd", "見て", "example.com/abcd"],
    // Not a domain, although it has a dot.
    [12, "今天天气很好.我们去公园/散步吧", "今天天气很好.", "我们去公园/散步吧"],
    [12, "とても長い文章.これは:テストです", "とても長い文章.", "これは:テストです"],
  ] as [number, string, ...string[]][]) {
    expect(textsOf(split(text, limit(room), 100)), text).toEqual(parts);
  }
});

test("only cuts a word that is longer than a post, and never an emoji", () => {
  const long = "a".repeat(25);
  expect(textsOf(split(`Hi ${long} you there`, limit(10), 100))).toEqual([
    "Hi",
    "a".repeat(10),
    "a".repeat(10),
    "aaaaa you",
    "there",
  ]);
  const family = "👩‍👩‍👧‍👦";
  expect(textsOf(split(family.repeat(5), limit(2 * family.length + 3), 100))).toEqual([
    family.repeat(2),
    family.repeat(2),
    family,
  ]);
  // Not even one of them fits.
  expect(split(family, limit(5), 100)).toBeNull();
  // The space in a price does not end a line, but it is still better than to cut a word.
  const price = (room: number) => textsOf(split("Only 1000\u00A0euros now", limit(room), 100));
  expect(price(9)).toEqual(["Only", "1000", "euros now"]);
  expect(price(10)).toEqual(["Only", "1000\u00A0euros", "now"]);
});

test("a link, a mention or a hashtag is never cut", () => {
  for (const whole of [
    `https://example.com/${"a".repeat(20)}`,
    `a.example?q=${"語".repeat(20)}`,
    `café.fr/${"a".repeat(20)}`,
    `cafe\u0301.fr/${"a".repeat(20)}`,
    `www2.müller.de/${"a".repeat(20)}`,
    `пример.рф/${"a".repeat(20)}`,
    `उदाहरण.भारत/${"a".repeat(20)}`,
    `#${"語".repeat(30)}`,
    `@${"a".repeat(30)}`,
  ]) {
    const { length } = whole;
    expect(textsOf(split(`One two ${whole} three`, limit(length), 100))).toEqual([
      "One two",
      whole,
      "three",
    ]);
    // In the middle of a word that is too long.
    const word = "b".repeat(length - 1);
    expect(textsOf(split(`${word}/${whole}`, limit(length), 100))?.join("")).toBe(
      `${word}/${whole}`,
    );
    // There is no post that it fits into.
    expect(split(`One two ${whole} three`, limit(length - 1), 100)).toBeNull();
  }
  // The part that makes it a link comes long after the end of the post.
  expect(split(`${`${"a".repeat(55)}.`.repeat(4)}café.fr/files`, limit(120), 100)).toBeNull();
});

test("a name from the address book is never cut, and counts as what goes out", () => {
  const alice = "@{Alice Rossi}";
  const parts = (text: string, handle: string, text_limit: number) => {
    const people = [{ name: "Alice Rossi", texts: { linkedin: handle } }];
    return textsOf(split(text, measureFor([{ ...LINKEDIN, text_limit }], { people }), 100));
  };
  const text = `One two three ${alice}, four`;
  const [long, short] = ["Alice Maria Rossi-Bianchi", "Al"];
  expect(parts(text, long, 40)).toEqual([`One two three ${alice},`, "four"]);
  expect(parts(text, long, 39)).toEqual(["One two three", `${alice}, four`]);
  expect(parts(text, long, 38)).toEqual(["One two three", `${alice}, four`]);
  expect(parts(text, short, 17)).toEqual([`One two three ${alice},`, "four"]);
  expect(parts(text, short, 16)).toEqual(["One two three", `${alice}, four`]);
  // There is no post that it fits into.
  expect(parts(text, long, 24)).toBeUndefined();
  expect(parts(`https://a.example/${alice} four`, short, 20)).toEqual([
    `https://a.example/${alice}`,
    "four",
  ]);
  // A part of the name can be longer than the whole handle.
  const settings = { spoiler_text: "w".repeat(490) };
  const people = [{ name: "Alice Rossi", texts: { mastodon: "@alice123" } }];
  const measureHere = measureFor([MASTODON], { settings, people });
  for (const start of ["Hi", "Hello"]) {
    expect(textsOf(split(`${start} ${alice}`, measureHere, 100))).toEqual([start, alice]);
  }
});

test("every network counts in its own way, and for a part of a thread", () => {
  const link = `https://example.com/${"a".repeat(200)}`;
  // A link counts as 23 on X, and has 220 characters on Telegram.
  const text = `${"One two ".repeat(28)}${link} ${link} ${link}`;
  expect(split(text, measureFor([TELEGRAM]), 100)).toHaveLength(1);
  expect(textsOf(split(text, measureFor([X]), 100))).toEqual([
    `${"One two ".repeat(28)}${link} ${link}`,
    link,
  ]);
  // A caption on Telegram has less room than the messages after it.
  const words = "word ".repeat(1_000).trim();
  const caption = split(words, measureFor([TELEGRAM], { files: ["image"] }), 100);
  expect(textsOf(caption)?.map(({ length }) => length)).toEqual([1_024, 3_974]);
  // A content warning takes room in every post.
  const settings = { spoiler_text: "w".repeat(400) };
  const warned = split(words, measureFor([MASTODON], { settings }), 100);
  expect(
    textsOf(warned)
      ?.slice(0, -1)
      .every(({ length }) => length === 99),
  ).toBe(true);
  // Bluesky also counts bytes: 25 for each of these.
  const family = "👩‍👩‍👧‍👦";
  const families = split(family.repeat(290), measureFor([BLUESKY]), 100);
  expect(families?.length).toBeLessThanOrEqual(4);
  for (const { text } of families ?? []) {
    expect(new TextEncoder().encode(text).length).toBeLessThanOrEqual(3_000);
  }
});

test("says beforehand whether it makes sense to split a text", () => {
  const measureHere = measureFor([MASTODON]);
  expect(canSplit("word ".repeat(200), measureHere)).toBe(true);
  // Only the space at the end is too much.
  expect(canSplit(`word${" ".repeat(600)}`, measureHere)).toBe(false);
  // There is no room for a letter.
  expect(canSplit(`${"\n".repeat(600)}word`, measureHere)).toBe(false);
  const settings = { spoiler_text: "w".repeat(500) };
  expect(canSplit("Hello", measureFor([MASTODON], { settings }))).toBe(false);
});

test("needs as many posts as it is allowed to make", () => {
  expect(split("One two three", limit(5), 3)).toHaveLength(3);
  expect(split("One two three", limit(5), 2)).toBeNull();
});

/** Always the same ones, so that a problem can be found again. */
function randomNumbers(state: number) {
  return (limit: number) => {
    state = (Math.imul(state, 1_664_525) + 1_013_904_223) >>> 0;
    return (state >>> 16) % limit;
  };
}

const LINK = "https://example.com/some/path?with=a&query=1";
/** The links, mentions and hashtags of the random texts. */
const WHOLE = /@\{[^}]*\}|(?:https:\/\/|example\.com\/|[@#])(?:@\{[^}]*\}|[^\s<>“”「」、。])*/g;
const everywhere = (text: string) =>
  Object.fromEntries(["mastodon", "bluesky", "x", "linkedin", "telegram"].map((id) => [id, text]));
const PEOPLE = [
  { name: "Alice Rossi", texts: everywhere("@alice.maria.rossi-bianchi@mastodon.example") },
  { name: "Bob of the bakery", texts: everywhere("@bob") },
];
const WORDS =
  `a I word longer-word e.g. Dr. J. 3.14 don't Supercalifragilistic ${"x".repeat(90)} שלום עולם مرحبا بالعالم עִבְרִית
  今天天气很好。我们去公园 日本語、テスト สวัสดีครับ 한국어 é n̈ 👩‍👩‍👧‍👦 👍🏽 🇮🇹🇫🇷 1️⃣ ❤️‍🔥 🎉🎉🎉 ${LINK} example.com/path
  @user@mastodon.example @acme.example #hashtag #日本語タグ (https://example.com/a_(b)) “quoted” end. what? wow! 「はい」`
    .split(/\s+/)
    .concat("@{Alice Rossi}", "@{Bob of the bakery}", "@{Nobody I know}");
const SPACES = [" ", " ", " ", " ", " ", " ", "\n", "\n\n", "  ", " \n \n ", "\u00A0", ""];

test("no random text loses anything, and every part fits", () => {
  const random = randomNumbers(7);
  const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });
  const measures = [
    [MASTODON, BLUESKY],
    [X],
    [{ ...LINKEDIN, text_limit: 120 }, X],
    [{ ...TELEGRAM, text_limit: 100 }],
  ].map((channels) => measureFor(channels as Channel[], { people: PEOPLE }));
  let [cuts, nothing] = [0, 0];
  for (let run = 0; run < 200; run++) {
    const measureHere = measures[run % measures.length] as (typeof measures)[number];
    let text = "";
    for (let count = random(80); count > 0; count--) {
      text += WORDS[random(WORDS.length)] as string;
      text += SPACES[random(SPACES.length)] as string;
    }
    const parts = split(text, measureHere, 1_000);
    const context = `run ${run}: ${JSON.stringify(text)}`;
    const wholes = [...text.matchAll(WHOLE)];
    if (!parts) {
      nothing++;
      const isTooLong = ([whole]: RegExpExecArray) => measureHere(whole, 1)?.isTooLong;
      expect(wholes.some(isTooLong), context).toBe(true);
      continue;
    }
    expect(parts.map(({ text, space }) => text + space).join(""), context).toBe(text);
    const starts = new Set(Array.from(graphemes.segment(text), ({ index }) => index));
    const words = [...text.matchAll(/(?:@\{[^}]*\}|\S)+/g)];
    let at = 0;
    for (const [place, part] of parts.entries()) {
      expect(part.text.trim(), context).not.toBe("");
      expect(part.space.trim(), context).toBe("");
      expect(measureHere(part.text, place)?.isTooLong, context).toBe(false);
      at += part.text.length + part.space.length;
      if (at < text.length) {
        cuts++;
        expect(starts.has(at), context).toBe(true);
        const isIn = ({ index, 0: it }: RegExpExecArray) =>
          index < at && at < index + it.replace(/[.,:;!?]+$/, "").length;
        expect(wholes.some(isIn), context).toBe(false);
        // A word that fits into a post is only cut in a language without spaces.
        const word = words.find(isIn)?.[0];
        if (
          word &&
          !measureHere(word, 1)?.isTooLong &&
          !/[\p{scx=Han}\p{scx=Kana}\p{scx=Hira}\p{scx=Thai}]/u.test(word)
        ) {
          throw new Error(`${word} was cut. ${context}`);
        }
      }
    }
  }
  expect(cuts).toBeGreaterThan(300);
  expect(nothing).toBeLessThan(40);
});

// It takes less than a second, but many times as long if every hashtag is compared with every word.
test("a very long text does not take long", { timeout: 15_000 }, () => {
  const measureHere = measureFor([MASTODON, BLUESKY, X, TELEGRAM]);
  expect(split("Some words of a text. ".repeat(4_500), measureHere, 100)).toBeNull();
  expect(split("天气很好".repeat(25_000), measureHere, 100)).toBeNull();
  expect(split("天气#很好、".repeat(33_000), limit(100_000), 100)).toHaveLength(2);
});
