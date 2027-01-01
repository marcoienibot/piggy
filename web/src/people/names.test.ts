// @vitest-environment node
import * as rules from "piggy-rules";
import { expect, test } from "vitest";
import type { Person } from "../sync/db";
import { NAME, placeIn, startedName } from "./names";

const PEOPLE: Person[] = [
  { name: "Alice Rossi", texts: { x: "@alice", mastodon: "@alice@social.example.com" } },
  { name: "Bob", texts: { mastodon: "🐷" } },
];

test("finds the place in the text of the user for one in the text of a network", () => {
  const text = "Hi @{Alice Rossi} and @{Bob}!";
  for (const platform of ["twitter", "mastodon", "linkedin"]) {
    const written = rules.writeOut(text, platform, PEOPLE);
    const placeOf = (words: string) => placeIn(written, written.text.indexOf(words));
    expect(placeOf("Hi")).toBe(0);
    expect(placeOf(" and")).toBe(text.indexOf(" and"));
    expect(placeOf("!")).toBe(text.indexOf("!"));
    expect(placeIn(written, written.text.length)).toBe(text.length);
  }
  const written = rules.writeOut(text, "mastodon", PEOPLE);
  // Somewhere in a handle is where the name starts.
  expect(placeIn(written, written.text.indexOf("social"))).toBe(text.indexOf("@{Alice"));
  expect(placeIn(written, written.text.indexOf("🐷") + 1)).toBe(text.indexOf("@{Bob"));
});

test.each([
  "Hi @{Alice Rossi}!",
  "@{李}",
  "(@{3M})",
  // A letter that is a mark, and a number that is no digit.
  "@{\u0345a}",
  "@{½}",
  "Hi @alice",
  "@{Alice",
  "@{ a = 1 }",
  "@{a=1}",
  "@{$ref}",
  "@{_a}",
  "@{Alice }",
  "@{Alice\u00a0}",
  "@{Alice\tRossi}",
  `@{${"🐷".repeat(99)}}`,
  `@{a${"🐷".repeat(99)}}`,
  `@{a${"🐷".repeat(100)}}`,
  "HEAD@{1}",
  "感谢@{Alice Rossi}",
  "Thanks to@{Alice Rossi}",
  "@{ a = 1 }@{Bob}",
])("the browser and the rules agree on whether %o names somebody", (text) => {
  const post = { service: "direct" as const, platform: "mastodon", settings: {} };
  const { problems } = rules.check({ ...post, segments: [{ text }] });
  expect(NAME.test(text)).toBe(problems.some(({ code }) => code === "unknown_person"));
});

test.each([
  // `|` is the cursor.
  ["Hi @|", "", "@"],
  ["@Al|", "Al", "@Al"],
  ["(@Alice R|)", "Alice R", "@Alice R"],
  ["Hi @{Al|", "Al", "@{Al"],
  ["Hi @{Al|ice Rossi} and Bob", "Al", "@{Alice Rossi}"],
  ["Hi @{Al|ice @Acme} and Bob", "Al", "@{Alice @Acme}"],
  ["Hi @{Alice @Ac|me} and Bob", "Alice @Ac", "@{Alice @Acme}"],
  ["Hi @Al|ice and @{Bob}", "Al", "@Al"],
  // Without a space before it.
  ["感谢@Al|", "Al", "@Al"],
  ["ありがとう@|", "", "@"],
  ["🎉@Al|", "Al", "@Al"],
  ["Danke:@Al|", "Al", "@Al"],
  ["„@Al|“", "Al", "@Al"],
  ["—@{Al|", "Al", "@{Al"],
  ["Bob/@Al|", "Al", "@Al"],
  ["https://example.com。感谢@Al|", "Al", "@Al"],
  ["https://example.com/感谢@Al|", "Al", "@Al"],
  ["サッカー@Al|", "Al", "@Al"],
  ["ขอบคุณที่@Al|", "Al", "@Al"],
  // The last character of these is no letter, but a mark that says how the one before it looks.
  ["❤\ufe0f@Al|", "Al", "@Al"],
  ["1\ufe0f\u20e3@Al|", "Al", "@Al"],
  ["https://example.com @Al|", "Al", "@Al"],
  // The user has just deleted some of it.
  ["Hi @{|}!", "", "@{}"],
  ["Hi @{Alice |}!", "Alice ", "@{Alice }"],
  ["Hi @{| Rossi}!", "", "@{ Rossi}"],
  ["Hi @|{Alice Rossi}!", "", "@{Alice Rossi}"],
  // The bracket at the end belongs to something else.
  ['{ author: "@{Al|", caption: "Keep me" }', "Al", "@{Al"],
  [`{ author: "@{Al|", caption: "${"Keep me".repeat(15)}"}`, "Al", "@{Al"],
  ['{ author: "@{|" }', "", "@{"],
  ["{ author: @{Al| }", "Al", "@{Al"],
])("in %o, the user is writing %o", (text, typed, part) => {
  const place = startedName(text.replace("|", ""), text.indexOf("|"));
  expect(place?.typed).toBe(typed);
  expect(text.replace("|", "").slice(place?.start, place?.end)).toBe(part);
});

test.each([
  "Hi|",
  "me@al|",
  "me1@al|",
  "me_@al|",
  "jos\u00e9@al|",
  "jose\u0301@al|",
  "jane+@al|",
  "@сергей@al|",
  "सेतु@al|",
  "@alice@al|",
  "@{Alice Rossi}|",
  "@al\n|",
  "https://example.com/@al|",
  "看https://example.com/?to=@al|",
  "example.com/@al|",
  "example.com:8080/@al|",
  "https://example.com/caf\u00e9/@al|",
  "https://example.com/привет/@al|",
  "|@al",
])("in %o, there is no name before the cursor", (text) => {
  expect(startedName(text.replace("|", ""), text.indexOf("|"))).toBeNull();
});

test("a long text without spaces takes no time", () => {
  for (const words of ["@", "a", ".ab/", "://", "a.", "\u00e9.", "\u0301"]) {
    const text = words.repeat(100_000 / words.length);
    const start = performance.now();
    startedName(`${text}@`, text.length + 1);
    startedName(`${text} @`, text.length + 2);
    expect(performance.now() - start).toBeLessThan(2_000);
  }
});
