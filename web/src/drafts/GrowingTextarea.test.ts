import { expect, test } from "vitest";
import { movedCursor } from "./GrowingTextarea";

test.each([
  ["before the change", "one two", "one three", 2, 2],
  ["after the change", "one two", "zero two", 5, 6],
  ["after inserted text", "two", "one two", 0, 0],
  ["at the end", "one two", "one two three", 7, 7],
  ["inside removed text", "one two three", "one three", 6, 5],
  ["in the same text", "aaa", "aaa", 2, 2],
])("the cursor stays in place %s", (_, before, after, cursor, expected) => {
  expect(movedCursor(before, after, cursor)).toBe(expected);
});
