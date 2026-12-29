// Checks the WASM build from JavaScript. Build it first: see the README.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { catalog, check, find, initSync } from "../pkg/piggy_rules.js";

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
  assert.equal(catalog().length, 12 + 35);
  assert.equal(catalog().find(({ platform }) => platform.aliases.includes("wrapcast")).platform.name, "Farcaster");
});

test("a platform has more than one name", () => {
  assert.equal(find("buffer", "twitter").platform.name, "X");
  assert.equal(find("postiz", "warpcast").platform.name, "Farcaster");
  assert.equal(find("buffer", "reddit"), undefined);
  assert.throws(() => find("myspace", "x"), /myspace/);
});
