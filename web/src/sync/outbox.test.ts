// @vitest-environment node
import { afterEach, beforeEach, expect, test } from "vitest";
import { Db, getRow, type Post, type Segment, view, type WireRow } from "./db";
import { newId } from "./ids";
import { addMedia, deletePost, saveAltText, savePost } from "./mutations";
import {
  finishPull,
  finishPush,
  finishUpload,
  getPosition,
  nextUpload,
  refuseUpload,
  takeBatch,
} from "./outbox";

let db: Db;

beforeEach(() => {
  db = new Db(newId(), () => {});
});
afterEach(() => db.delete());

const POST = newId();
const SEGMENT = newId();

function text(text: string, ...media_ids: string[]): Segment[] {
  return [{ id: SEGMENT, text, media_ids }];
}

function wirePost(seq: number, segments: Segment[] | null): WireRow<"post"> {
  const data = segments && { segments, copies: [], deleted_at: null };
  return { entity: "post", id: POST, seq, data };
}

async function shown() {
  return view(await getRow(db, "post", POST));
}

const accept = (id: string) => ({ id, error: null });

/** Adds an image to the post, like the composer does. */
async function attach(from: Segment[], to: (media: string) => Segment[]) {
  const media = newId();
  const file = new File(["bytes"], "pig.png", { type: "image/png" });
  await db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    await addMedia(db, media, file);
    await savePost(db, POST, from, to(media));
  });
  return media;
}

test("keystrokes are collected in one change until it is sent", async () => {
  await savePost(db, POST, [], text("a"));
  await savePost(db, POST, text("a"), text("ab"));
  const [first] = await takeBatch(db, 100);
  expect(first).toMatchObject({ type: "save_post", base: [], segments: text("ab") });

  // The server may have the first change by now, so it stays as it is.
  await savePost(db, POST, text("ab"), text("abc"));
  const batch = await takeBatch(db, 100);
  expect(batch).toMatchObject([first, { base: text("ab"), segments: text("abc") }]);
  expect(batch[1]?.id).not.toBe(first?.id);
});

test("an editor that did not see the latest change does not overwrite it", async () => {
  await savePost(db, POST, [], text("a"));
  await savePost(db, POST, text(""), text("b"));
  expect(await takeBatch(db, 100)).toMatchObject([
    { base: [], segments: text("a") },
    { base: text(""), segments: text("b") },
  ]);
});

test("the server's version shows up when nothing is waiting any more", async () => {
  await savePost(db, POST, [], text("mine"));
  const [first] = await takeBatch(db, 100);
  await savePost(db, POST, text("mine"), text("mine too"));
  await finishPush(db, { results: [accept(first?.id ?? "")], rows: [wirePost(1, text("merged"))] });
  expect((await shown())?.segments).toEqual(text("mine too"));

  const [second] = await takeBatch(db, 100);
  await finishPush(db, {
    results: [accept(second?.id ?? "")],
    rows: [wirePost(2, text("merged too"))],
  });
  expect((await shown())?.segments).toEqual(text("merged too"));
  expect(await getPosition(db)).toEqual({ since: 0, idle: true });
});

test("a refused change is undone and kept for the user", async () => {
  await finishPull(db, 0, { rows: [wirePost(1, text("theirs"))], seq: 1 });
  await deletePost(db, POST, text("theirs"));
  const [change] = await takeBatch(db, 100);
  const error = "Somebody changed it.";
  await finishPush(db, { results: [{ id: change?.id ?? "", error }], rows: [] });
  expect(await shown()).toMatchObject({ deleted_at: null });
  expect(await db.failures.toArray()).toEqual([{ id: change?.id, error, change }]);
});

test("a refused new post leaves no trace but the failure", async () => {
  await savePost(db, POST, [], text("mine"));
  const [change] = await takeBatch(db, 100);
  await finishPush(db, { results: [{ id: change?.id ?? "", error: "No." }], rows: [] });
  expect(await db.rows.count()).toBe(0);
  expect(await db.failures.count()).toBe(1);
});

test("an older version of a row never replaces a newer one", async () => {
  await finishPull(db, 0, { rows: [wirePost(5, text("new"))], seq: 5 });
  await finishPush(db, { results: [], rows: [wirePost(3, text("old"))] });
  expect((await shown())?.segments).toEqual(text("new"));
});

test("a row that is gone disappears, unless it has changes that wait", async () => {
  await finishPull(db, 0, { rows: [wirePost(1, text("a"))], seq: 1 });
  await savePost(db, POST, text("a"), text("ab"));
  await finishPull(db, 1, { rows: [wirePost(2, null)], seq: 2 });
  expect((await shown())?.segments).toEqual(text("ab"));

  const [change] = await takeBatch(db, 100);
  await finishPush(db, { results: [accept(change?.id ?? "")], rows: [wirePost(2, null)] });
  expect(await db.rows.count()).toBe(0);
});

test("starts over when the server lost changes, and keeps what only this browser has", async () => {
  const id = newId();
  const onlyHere: WireRow = { ...wirePost(9, text("after the backup")), id };
  await finishPull(db, 0, { rows: [wirePost(8, text("a")), onlyHere], seq: 9 });

  expect(await finishPull(db, 9, { rows: [], seq: 5 })).toBe(true);
  expect(await getPosition(db)).toMatchObject({ since: 0 });
  await finishPull(db, 0, { rows: [wirePost(4, text("from the backup"))], seq: 5 });
  expect((await shown())?.segments).toEqual(text("from the backup"));
  expect((await getRow(db, "post", id))?.server).toMatchObject({
    segments: text("after the backup"),
  });
});

test("an answer to an old question does not move the cursor", async () => {
  await finishPull(db, 0, { rows: [wirePost(5, text("a"))], seq: 5 });
  expect(await finishPull(db, 0, { rows: [wirePost(3, text("b"))], seq: 3 })).toBe(true);
  expect(await getPosition(db)).toMatchObject({ since: 5 });
});

test("stores entities that only a newer version of the app knows", async () => {
  const row = { entity: "channel", id: newId(), seq: 1, data: { name: "x" } } as unknown as WireRow;
  await finishPull(db, 0, { rows: [row], seq: 1 });
  expect(await db.rows.toArray()).toMatchObject([{ entity: "channel", server: { name: "x" } }]);
});

test("words go ahead and the file follows after its upload", async () => {
  const media = await attach([], (media) => text("Look", media));
  await saveAltText(db, media, POST, "", "A pig");

  const [words, ...rest] = await takeBatch(db, 100);
  expect(words).toMatchObject({ base: [], segments: text("Look") });
  expect(rest).toEqual([]);
  expect((await shown())?.segments).toEqual(text("Look", media));

  // Text written during the upload does not wait either.
  await savePost(db, POST, text("Look", media), text("Look here", media));
  const again = await takeBatch(db, 100);
  expect(again).toMatchObject([words, { base: text("Look"), segments: text("Look here") }]);
  expect(again).toHaveLength(2);

  expect((await nextUpload(db))?.id).toBe(media);
  const data = { mime: "image/png", size: 5, width: 1, height: 1, alt_text: "" };
  await finishUpload(db, { entity: "media", id: media, seq: 3, data });
  expect(await takeBatch(db, 100)).toMatchObject([
    words,
    { type: "save_alt_text", text: "A pig" },
    again[1],
    { base: text("Look here"), segments: text("Look here", media) },
  ]);
  expect(await db.blobs.count()).toBe(1);
});

test("a deletion after an unsent file keeps its place in the order", async () => {
  await savePost(db, POST, [], text("a"));
  await takeBatch(db, 100);
  const media = await attach(text("a"), (media) => text("ab", media));
  await deletePost(db, POST, text("ab", media));
  // Sending the words first would need a change after the deletion, which would undo it.
  expect(await takeBatch(db, 100)).toHaveLength(1);
});

test("a refused file is taken out of the post, and the words stay", async () => {
  const media = await attach([], (media) => text("Look", media));
  await saveAltText(db, media, POST, "", "A pig");
  await refuseUpload(db, media, "Not an image.");
  expect((await shown())?.segments).toEqual(text("Look"));
  expect(await takeBatch(db, 100)).toMatchObject([{ segments: text("Look") }]);
  expect(await db.failures.toArray()).toMatchObject([
    { error: "Not an image.", change: { type: "upload", name: "pig.png" } },
  ]);
  expect(await db.blobs.count()).toBe(0);
  expect(await getRow(db, "media", media)).toBeUndefined();
});

test("a file that was removed again is not uploaded", async () => {
  const media = await attach([], (media) => text("Look", media));
  await savePost(db, POST, text("Look", media), text("Look"));
  expect(await nextUpload(db)).toBeUndefined();
  expect(await db.blobs.count()).toBe(0);
  expect(await db.outbox.count()).toBe(1);
});

test("a video is not stored twice", async () => {
  const media = newId();
  await db.transaction("rw", db.rows, db.outbox, db.blobs, () =>
    addMedia(db, media, new File(["bytes"], "pig.mp4", { type: "video/mp4" })),
  );
  const data = { mime: "video/mp4", size: 5, width: null, height: null, alt_text: "" };
  await finishUpload(db, { entity: "media", id: media, seq: 1, data });
  expect(await db.blobs.count()).toBe(0);
  expect(view(await getRow(db, "media", media))).toEqual(data);
});

test("large changes go in several batches, and one that is too large goes alone", async () => {
  const ids = [newId(), newId(), newId()];
  const lengths = [600_000, 300_000, 300_000];
  for (const [index, id] of ids.entries()) {
    await savePost(db, id, [], text("x".repeat(lengths[index] ?? 0)));
  }
  for (const id of ids) {
    const batch = await takeBatch(db, 100);
    expect(batch).toMatchObject([{ post: id }]);
    await finishPush(db, { results: batch.map(({ id }) => accept(id)), rows: [] });
  }
});

test("using a copy removes it", async () => {
  const copy = { id: newId(), of: SEGMENT, text: "mine" };
  const row = wirePost(1, text("theirs"));
  await finishPull(db, 0, {
    rows: [{ ...row, data: { ...(row.data as Post), copies: [copy] } }],
    seq: 1,
  });
  await savePost(db, POST, text("theirs"), text("mine"), [copy.id]);
  expect(await shown()).toMatchObject({ segments: text("mine"), copies: [] });
  expect(await takeBatch(db, 100)).toMatchObject([{ drop_copies: [copy.id] }]);
});
