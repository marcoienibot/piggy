// Checks the WASM build from JavaScript. Build it first: see the README.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { catalog, check, clean, find, form, initSync, isName, network, writeOut } from "../pkg/piggy_rules.js";

initSync({ module: readFileSync(new URL("../pkg/piggy_rules_bg.wasm", import.meta.url)) });

test("the overflow offset works with slice()", () => {
  const text = "👨‍👩‍👧".repeat(300) + "too much";
  const { counts, problems } = check({ service: "buffer", platform: "bluesky", segments: [{ text }] });
  assert.deepEqual(counts, [{ used: 308, limit: 300, overflow_at: 2400 }]);
  assert.equal(text.slice(counts[0].overflow_at), "too much");
  assert.deepEqual(
    problems.map(({ severity, code, segment }) => ({ severity, code, segment })),
    [{ severity: "error", code: "text_too_long", segment: 0 }],
  );
});

test("settings are plain objects", () => {
  const post = {
    service: "postiz",
    platform: "reddit",
    segments: [{ text: "Hi", media: [{ mime: "image/png", bytes: 1000, alt_text: "A pig" }] }],
    settings: {
      subreddit: [{ value: { subreddit: "rust", title: "", type: "media", is_flair_required: false } }],
    },
  };
  assert.deepEqual(
    check(post).problems.map(({ code, setting }) => ({ code, setting })),
    [{ code: "setting_missing", setting: "subreddit.0.value.title" }],
  );
});

test("an undefined field is the same as no field", () => {
  const media = [{ mime: "image/png", bytes: 1000, width: undefined, height: undefined, alt_text: undefined }];
  const post = {
    service: "buffer",
    platform: "twitter",
    segments: [{ text: "Hi", media }, { text: "Hi", media: undefined }],
    settings: undefined,
    reported_limit: undefined,
    reminder: undefined,
  };
  assert.deepEqual(check(post).problems, []);
});

test("wrong input throws, and the module still works after it", () => {
  assert.throws(() => check({ service: "myspace", platform: "x", segments: [] }), /myspace/);
  assert.equal(check({ service: "buffer", platform: "twitter", segments: [{ text: "Hi" }] }).problems.length, 0);
});

test("the catalog has every platform", () => {
  assert.equal(catalog().length, 12 + 35 + 6);
  assert.equal(catalog().find(({ platform }) => platform.aliases.includes("wrapcast")).platform.name, "Farcaster");
});

test("a platform has more than one name", () => {
  assert.equal(find("buffer", "twitter").platform.name, "X");
  assert.equal(find("postiz", "warpcast").platform.name, "Farcaster");
  assert.equal(find("direct", "mastodon").platform.name, "Mastodon");
  assert.equal(find("direct", "bluesky").platform.name, "Bluesky");
  assert.equal(find("buffer", "reddit"), undefined);
  assert.throws(() => find("myspace", "x"), /myspace/);
});

test("the form says what applies now", () => {
  const post = { service: "buffer", platform: "googlebusiness", segments: [{ text: "Hi" }], settings: { type: "offer" } };
  const field = (path) => form(post).find((field) => field.path === path);
  assert.deepEqual(field("detailsOffer.title"), {
    path: "detailsOffer.title",
    label: "offer title",
    check: { text: { min: 1, max: 58, forbidden: "" } },
    used: true,
    required: true,
  });
  assert.equal(field("detailsEvent.title").used, false);
});

test("clean settings are plain objects", () => {
  const settings = { type: "event", detailsEvent: { title: "Party", isFullDayEvent: true }, detailsOffer: { title: "" } };
  const post = { service: "buffer", platform: "googlebusiness", segments: [{ text: "Hi" }], settings };
  assert.deepEqual(clean(post), { type: "event", detailsEvent: { title: "Party", isFullDayEvent: true } });
  assert.deepEqual(clean({ ...post, settings: undefined }), {});
});

test("names are written out, with places that work with slice()", () => {
  const people = [{ id: "1", name: "Alice Rossi", texts: { x: "@alice" } }];
  const text = "🐷 Thanks, @{Alice Rossi}!";
  const written = writeOut(text, "twitter", people);
  assert.deepEqual(written, {
    text: "🐷 Thanks, @alice!",
    people: [{ at: 11, length: 14, name: "Alice Rossi", text: "@alice" }],
  });
  const [{ at, length }] = written.people;
  assert.equal(text.slice(at, at + length), "@{Alice Rossi}");
  assert.equal(writeOut(text, "facebook", people).text, "🐷 Thanks, Alice Rossi!");
  assert.deepEqual([isName("Alice"), isName("{Alice}")], [true, false]);
});

test("a network says how to tag somebody", () => {
  assert.deepEqual(network("twitter"), { id: "x", name: "X", example_tag: "@alice" });
  assert.deepEqual(network("linkedin-page"), { id: "linkedin", name: "LinkedIn", example_tag: undefined });
  assert.deepEqual(network("myspace"), { id: "myspace", name: undefined, example_tag: undefined });
});
