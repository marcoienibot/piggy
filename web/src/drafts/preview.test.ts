import { expect, test } from "vitest";
import { NO_CHANNELS, type Post } from "../sync/db";
import { newId } from "../sync/ids";
import { storedImage } from "../testing";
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
  expect(previewOf(post(text), new Map())).toBe(preview);
});

test("a preview of a long text is short, and does not end with half an emoji", () => {
  const preview = previewOf(post("", "🐷".repeat(50_000)), new Map());
  expect(preview).toBe(`${"🐷".repeat(300)}…`);
  expect(nameOf(post("🐷".repeat(100)), new Map())).toBe("🐷".repeat(60));
});

const files = new Map([
  ["barn", storedImage("The red barn\n\nat noon")],
  ["cow", storedImage("A cow")],
  ["photo", storedImage(" ")],
  ["clip", { ...storedImage(), mime: "video/mp4" }],
  ["film", { ...storedImage(), mime: "video/quicktime" }],
]);
const part = (text: string, ...media_ids: string[]) => ({ id: newId(), text, media_ids });
const own = (...segments: Post["segments"]) => ({ segments, settings: {}, reminder: null });

test.each<[string, Partial<Post>]>([
  ["Shared", { segments: [part("", "barn"), part("Shared")], variants: { x: own(part("Own")) } }],
  ["Own", { segments: [part(" ", "barn")], variants: { y: own(part("")), x: own(part("Own")) } }],
  ["Empty draft", { variants: { unchosen: own(part("Own", "barn")) } }],
  ["Empty draft", { segments: [part("\n")] }],
  ["Image", { segments: [part("", "photo")] }],
  ["Image: The red barn\nat noon", { segments: [part("", "barn")] }],
  ["Image: A cow", { variants: { x: own(part("", "cow")) } }],
  ["2 images: A cow", { segments: [part("", "photo"), part("", "cow")] }],
  ["Video", { segments: [part("", "clip")] }],
  ["2 videos", { segments: [part("", "clip", "film")] }],
  ["2 files: A cow", { segments: [part("", "clip", "cow")] }],
  // The server has not said yet what it is.
  ["File", { segments: [part("", "unknown")] }],
  // The channel has the same image.
  ["Image: A cow", { segments: [part("", "cow")], variants: { x: own(part("", "cow")) } }],
])("a draft is called “%s”", (name, draft) => {
  expect(previewOf({ ...post(), channels: ["y", "x"], ...draft }, files)).toBe(name);
});
