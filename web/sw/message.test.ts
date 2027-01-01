import { expect, test } from "vitest";
import { readMessage } from "./message";

test("shows what the server says", () => {
  const message = { title: "Not published on X", body: "Hello", tag: "1", path: "/drafts/1" };
  expect(readMessage(JSON.stringify(message))).toEqual(message);
});

test.each([undefined, "", "{", "null"])("shows something for %j too", (text) => {
  expect(readMessage(text)).toMatchObject({ title: "A post needs you", path: "/scheduled" });
});
