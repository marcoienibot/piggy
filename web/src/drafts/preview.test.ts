import { expect, test } from "vitest";
import { NO_CHANNELS } from "../sync/db";
import { newId } from "../sync/ids";
import { nameOf, previewOf } from "./preview";

const post = (...texts: string[]) => ({
  ...NO_CHANNELS,
  segments: texts.map((text) => ({ id: newId(), text, media_ids: [] })),
  copies: [],
  deleted_at: null,
});

test.each([
  ["blank lines", "SUMMER SALE\n\n \nHalf price", "SUMMER SALE\nHalf price"],
  ["blank lines at the start", "\n\n  Hello", "Hello"],
])("a preview has no room for %s", (_, text, preview) => {
  expect(previewOf(post(text))).toBe(preview);
});

test("a preview of a long text is short, and does not end with half an emoji", () => {
  const preview = previewOf(post("", "🐷".repeat(50_000)));
  expect(preview).toBe(`${"🐷".repeat(300)}…`);
  expect(nameOf(post("🐷".repeat(100)))).toBe("🐷".repeat(60));
});
