import { expect, test } from "vitest";
import { createdAt, newId } from "./ids";

test("makes version 7 ids that sort by age and tell their age", () => {
  const now = Date.UTC(2026, 11, 29, 12);
  const id = newId(now);
  expect(id).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
  expect(id < newId(now + 1)).toBe(true);
  expect(createdAt(id).getTime()).toBe(now);
});
