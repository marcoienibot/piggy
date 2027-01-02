// @vitest-environment node
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { loadGroups } from "../groups/groups";
import { loadPeople } from "../people/people";
import { storedImage } from "../testing";
import {
  AI_SETTINGS,
  Db,
  getRow,
  NO_CHANNELS,
  POSTING_TIMES,
  type Post,
  type Row,
  type Segment,
  type Settings,
  type Times,
  unsavedChanges,
  view,
  type WireRow,
  wipe,
} from "./db";
import { newId } from "./ids";
import {
  addChannel,
  deleteGroup,
  deletePerson,
  deletePost,
  filesOf,
  resetAiAction,
  restoreCopies,
  restorePost,
  restoreSegment,
  saveAiAction,
  saveAiSettings,
  saveAltText,
  saveGroup,
  savePerson,
  savePost,
  savePostingTimes,
  saveSettings,
  startDraft,
} from "./mutations";
import {
  finishPull,
  finishPush,
  finishUpload,
  getPosition,
  isComplete,
  keepFilesOnServer,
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
const X = newId();

function text(text: string, ...media_ids: string[]): Segment[] {
  return [{ id: SEGMENT, text, media_ids }];
}

function wirePost(seq: number, segments: Segment[] | null): WireRow<"post"> {
  const data = segments && { ...NO_CHANNELS, segments, copies: [], deleted_at: null };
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
  await db.blobs.put({ id: media, blob: file, name: file.name });
  await savePost(db, POST, from, to(media));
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
  expect(await getPosition(db)).toEqual({ since: 0, idle: true, seen: 2 });
});

test("a refused change is undone and kept for the user", async () => {
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("theirs"))], seq: 1 });
  const copies = [{ id: newId(), of: SEGMENT, text: "seen" }];
  await deletePost(db, POST, { segments: text("theirs"), copies });
  const [change] = await takeBatch(db, 100);
  const error = "Somebody changed it.";
  await finishPush(db, { results: [{ id: change?.id ?? "", error }], rows: [] });
  expect(change).toMatchObject({ copies: [copies[0]?.id] });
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
  await finishPull(db, { since: 0 }, { rows: [wirePost(5, text("new"))], seq: 5 });
  await finishPush(db, { results: [], rows: [wirePost(3, text("old"))] });
  expect((await shown())?.segments).toEqual(text("new"));
});

test("a row that is gone disappears, unless it has changes that wait", async () => {
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a"))], seq: 1 });
  await savePost(db, POST, text("a"), text("ab"));
  await finishPull(db, { since: 1 }, { rows: [wirePost(2, null)], seq: 2 });
  expect((await shown())?.segments).toEqual(text("ab"));

  const [change] = await takeBatch(db, 100);
  await finishPush(db, { results: [accept(change?.id ?? "")], rows: [wirePost(2, null)] });
  expect(await db.rows.count()).toBe(0);
});

test("a browser knows when it has had everything from the server", async () => {
  expect(await isComplete(db)).toBe(false);
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a"))], seq: 1 });
  // There can be more.
  expect(await isComplete(db)).toBe(false);
  await finishPull(db, { since: 1 }, { rows: [], seq: 1 });
  expect(await isComplete(db)).toBe(true);
  await finishPull(db, { since: 1 }, { rows: [wirePost(2, text("b"))], seq: 2 });
  expect(await isComplete(db)).toBe(true);

  // The server starts over, and its channels have to come again.
  await finishPull(db, { since: 2 }, { rows: [], seq: 1 });
  expect(await isComplete(db)).toBe(false);
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a"))], seq: 1 });
  expect(await isComplete(db)).toBe(false);
  await finishPull(db, { since: 1 }, { rows: [], seq: 1 });
  expect(await isComplete(db)).toBe(true);

  expect(await wipe(db, await unsavedChanges(db))).toBe(true);
  expect(await isComplete(db)).toBe(false);
});

test("a browser that used a version before this one needs one answer to know that it has everything", async () => {
  await db.meta.put({ key: "cursor", value: 5 });
  expect(await isComplete(db)).toBe(false);
  await finishPull(db, { since: 5 }, { rows: [], seq: 5 });
  expect(await isComplete(db)).toBe(true);
});

test("sends the drafts again when the server lost changes", async () => {
  const [onlyHere, deleted, media] = [newId(), newId(), newId()];
  const gone = { ...NO_CHANNELS, segments: [], copies: [], deleted_at: 1 };
  const lost: WireRow[] = [
    { ...wirePost(6, text("after the backup", media)), id: onlyHere },
    { entity: "post", id: deleted, seq: 7, data: gone },
  ];
  const data = storedImage("A pig");
  const image: WireRow = { entity: "media", id: media, seq: 9, data };
  await finishPull(
    db,
    { since: 0 },
    { rows: [wirePost(5, text("newer")), ...lost, image], seq: 9 },
  );
  await db.blobs.put({ id: media, blob: new Blob(["bytes"], { type: "image/png" }) });

  expect(await finishPull(db, { since: 9 }, { rows: [], seq: 4 })).toBe(true);
  expect(await getPosition(db)).toEqual({ since: 0, idle: false, seen: 0 });
  await finishPull(db, { since: 0 }, { rows: [wirePost(4, text("from the backup"))], seq: 4 });
  // Without a base, a text that differs from the server's ends up as a copy there.
  expect((await shown())?.segments).toEqual(text("newer"));
  const waiting = (await db.outbox.toArray()).map(({ change }) => change);
  expect(waiting).toMatchObject([
    { type: "save_post", post: POST, base: [], segments: text("newer") },
    { type: "save_post", post: onlyHere, base: [], segments: text("after the backup", media) },
    { type: "save_alt_text", media, base: "", text: "A pig" },
    { type: "upload" },
  ]);
});

test("a change that waits does not lose its words when the server lost what it builds on", async () => {
  const copy = { id: newId(), of: SEGMENT, text: "Sunday" };
  const row = wirePost(5, text("Tuesday morning"));
  const data = { ...(row.data as Post), copies: [copy] };
  await finishPull(db, { since: 0 }, { rows: [{ ...row, data }], seq: 5 });
  await savePost(db, POST, text("Tuesday morning"), text("Tuesday evening"));
  await takeBatch(db, 100);
  await savePost(db, POST, text("Tuesday evening"), text("Tuesday night"));

  await finishPull(db, { since: 5 }, { rows: [], seq: 4 });
  await finishPull(db, { since: 0 }, { rows: [wirePost(4, text("Monday morning"))], seq: 4 });
  expect(await shown()).toMatchObject({ segments: text("Tuesday night"), copies: [copy] });
  // First what the server had, and then the changes that build on it.
  expect(await takeBatch(db, 100)).toMatchObject([
    { base: [], segments: text("Tuesday morning"), add_copies: [copy] },
    { base: text("Tuesday morning"), segments: text("Tuesday evening"), add_copies: [] },
    { base: text("Tuesday evening"), segments: text("Tuesday night") },
  ]);
});

test("a push shows that the server lost changes, also if no pull followed it", async () => {
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a"))], seq: 1 });
  await savePost(db, POST, text("a"), text("ab"));
  const [change] = await takeBatch(db, 100);
  const answer = { results: [accept(change?.id ?? "")], rows: [wirePost(2, text("ab"))] };
  await finishPush(db, answer);

  const position = await getPosition(db);
  expect(position).toMatchObject({ since: 1, seen: 2 });
  await finishPull(db, position, { rows: [], seq: 1 });
  expect(await takeBatch(db, 100)).toMatchObject([{ base: [], segments: text("ab") }]);
});

test("a deleted draft keeps what was done to its image when the server lost changes", async () => {
  const media = newId();
  const data = storedImage("A pig");
  const image: WireRow = { entity: "media", id: media, seq: 2, data };
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a", media)), image], seq: 2 });
  await db.blobs.put({ id: media, blob: new Blob(["bytes"], { type: "image/png" }) });
  await saveAltText(db, media, POST, "A pig", "A boar");
  await deletePost(db, POST, { segments: text("a", media), copies: [] });
  await finishPull(db, { since: 2 }, { rows: [], seq: 1 });
  await finishPull(db, { since: 0 }, { rows: [{ ...image, seq: 1 }], seq: 1 });
  expect(await takeBatch(db, 100)).toMatchObject([
    { type: "save_post", segments: text("a", media) },
    { type: "save_alt_text", base: "", text: "A pig" },
    { type: "save_alt_text", base: "A pig", text: "A boar" },
    { type: "delete_post", alt_texts: { [media]: "A boar" } },
  ]);
});

test("an image that was removed stays removed when the server lost changes", async () => {
  const media = newId();
  const data = storedImage("A pig");
  const image: WireRow = { entity: "media", id: media, seq: 2, data };
  await finishPull(db, { since: 0 }, { rows: [wirePost(3, text("a", media)), image], seq: 3 });
  await db.blobs.put({ id: media, blob: new Blob(["bytes"], { type: "image/png" }) });
  await savePost(db, POST, text("a", media), text("a"));
  await finishPull(db, { since: 3 }, { rows: [], seq: 2 });
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a", media)), image], seq: 2 });
  // The server still has the image, so it has to know that it was there before.
  expect(await nextUpload(db)).toBeUndefined();
  expect(await takeBatch(db, 100)).toMatchObject([
    { base: [], segments: text("a", media) },
    { type: "save_alt_text", text: "A pig" },
    { base: text("a", media), segments: text("a"), alt_texts: { [media]: "A pig" } },
  ]);
});

test("a file that the server lost is uploaded again, although its post was never sent", async () => {
  const media = await attach([], (media) => text("a", media));
  const data = storedImage();
  await finishUpload(db, { entity: "media", id: media, seq: 2, data });
  await saveAltText(db, media, POST, "", "A pig");
  await finishPull(db, { since: 0 }, { rows: [], seq: 2 });
  await finishPull(db, { since: 2 }, { rows: [], seq: 1 });
  expect((await nextUpload(db))?.id).toBe(media);

  // Also if the draft was deleted in the meantime, and the user undoes that.
  const files = await filesOf(db, text("a", media));
  await deletePost(db, POST, { segments: text("a", media), copies: [] });
  expect(await nextUpload(db)).toBeUndefined();
  await restorePost(db, POST, text("a", media), files);
  expect((await nextUpload(db))?.id).toBe(media);
  expect(view(await getRow(db, "media", media))?.alt_text).toBe("A pig");
});

test("an upload says whether the AI may describe the image", async () => {
  const media = await attach([], (media) => text("a", media));
  expect((await nextUpload(db))?.describe).toBe(true);
  await saveAltText(db, media, POST, "", "A pig");
  expect((await nextUpload(db))?.describe).toBe(false);
});

test("a file waits until the server knows what the user chose for the AI", async () => {
  await attach([], (media) => text("a", media));
  await saveAiSettings(db, { describe_images: false });
  expect(await nextUpload(db)).toBeUndefined();
  const batch = await takeBatch(db, 100);
  await finishPush(db, { results: batch.map(({ id }) => accept(id)), rows: [] });
  expect(await nextUpload(db)).toBeDefined();
});

test("an undo keeps the alt text of an image that the server lost", async () => {
  const media = newId();
  const data = storedImage("A pig");
  const image: WireRow = { entity: "media", id: media, seq: 2, data };
  // The removal of the image has been sent already.
  await finishPull(db, { since: 0 }, { rows: [wirePost(3, text("a")), image], seq: 3 });
  await db.blobs.put({ id: media, blob: new Blob(["bytes"], { type: "image/png" }) });
  await savePost(db, POST, text("a"), text("a", media));
  await saveAltText(db, media, POST, "A pig", "A cow");
  await finishPull(db, { since: 3 }, { rows: [], seq: 1 });
  expect((await db.outbox.toArray()).map(({ change }) => change)).toMatchObject([
    { type: "save_post", base: [], segments: text("a") },
    { type: "save_post", base: text("a"), segments: text("a", media) },
    { type: "save_alt_text", base: "", text: "A pig" },
    { type: "save_alt_text", base: "A pig", text: "A cow" },
    { type: "upload" },
  ]);
  expect(view(await getRow(db, "media", media))?.alt_text).toBe("A cow");
});

test("a video leaves the browser once the server has it, also if its answer was lost", async () => {
  const media = await attach([], (media) => text("a", media));
  const data = { ...storedImage(), mime: "video/mp4" };
  await finishPull(
    db,
    { since: 0 },
    { rows: [{ entity: "media", id: media, seq: 1, data }], seq: 1 },
  );
  expect(await nextUpload(db)).toBeUndefined();
  expect(await db.blobs.count()).toBe(0);
});

test("an answer to an old question does not move the cursor", async () => {
  await finishPull(db, { since: 0 }, { rows: [wirePost(5, text("a"))], seq: 5 });
  expect(await finishPull(db, { since: 0 }, { rows: [wirePost(3, text("b"))], seq: 3 })).toBe(true);
  expect(await getPosition(db)).toMatchObject({ since: 5 });
});

test("stores entities that only a newer version of the app knows", async () => {
  const row = { entity: "channel", id: newId(), seq: 1, data: { name: "x" } } as unknown as WireRow;
  await finishPull(db, { since: 0 }, { rows: [row], seq: 1 });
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
  const data = storedImage();
  await finishUpload(db, { entity: "media", id: media, seq: 3, data });
  expect(await takeBatch(db, 100)).toMatchObject([
    words,
    { type: "save_alt_text", text: "A pig" },
    again[1],
    { base: text("Look here"), segments: text("Look here", media) },
  ]);
  expect(await db.blobs.count()).toBe(1);
});

test("a deletion does not wait for a file, and undoing it brings the file back", async () => {
  await savePost(db, POST, [], text("a"));
  await takeBatch(db, 100);
  const media = await attach(text("a"), (media) => text("ab", media));
  await saveAltText(db, media, POST, "", "A pig");
  const files = await filesOf(db, text("ab", media));
  await deletePost(db, POST, { segments: text("ab", media), copies: [] });

  expect(await takeBatch(db, 100)).toMatchObject([
    { segments: text("a") },
    { base: text("a"), segments: text("ab") },
    { type: "delete_post" },
  ]);
  expect(await nextUpload(db)).toBeUndefined();
  expect(await db.blobs.count()).toBe(0);

  await restorePost(db, POST, text("ab", media), files);
  expect(await shown()).toMatchObject({ segments: text("ab", media), deleted_at: null });
  expect((await nextUpload(db))?.id).toBe(media);
  expect(view(await getRow(db, "media", media))?.alt_text).toBe("A pig");
  const [last] = (await db.outbox.toArray()).slice(-2);
  expect(last?.change).toMatchObject({ base: text("ab"), segments: text("ab", media) });
});

test("undoing the removal of a segment keeps what was written since", async () => {
  const [one] = text("One") as [Segment];
  const two: Segment = { id: newId(), text: "Two", media_ids: [] };
  await savePost(db, POST, [], [one, two]);
  await savePost(db, POST, [one, two], [one]);
  await savePost(db, POST, [one], text("One and new words"));
  await restoreSegment(db, POST, two, 1, []);
  expect((await shown())?.segments).toEqual([...text("One and new words"), two]);

  // Another device may have brought it back, with more text.
  const now = [one, { ...two, text: "Two and more" }];
  await savePost(db, POST, [one, two], now);
  await restoreSegment(db, POST, two, 1, []);
  expect((await shown())?.segments).toEqual(now);
});

test("undoing the removal of a segment that another device changed keeps both texts", async () => {
  const [one] = text("One") as [Segment];
  const two: Segment = { id: newId(), text: "Two", media_ids: [] };
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, [one, two])], seq: 1 });
  const mine = { ...two, text: "Two, and more words" };
  await savePost(db, POST, [one, two], [one, mine]);
  await savePost(db, POST, [one, mine], [one]);
  const [sent] = await takeBatch(db, 100);
  const theirs = { ...two, text: "Two!" };
  await finishPush(db, { results: [accept(sent?.id ?? "")], rows: [wirePost(3, [one, theirs])] });

  await restoreSegment(db, POST, mine, 1, []);
  // Both texts seem to be written from nothing, so the server keeps the one that loses as a copy.
  expect(await takeBatch(db, 100)).toMatchObject([
    { base: [one, { ...two, text: "" }], segments: [one, mine] },
  ]);
});

test("an image can be removed after undoing the deletion of its draft", async () => {
  const media = newId();
  const data = storedImage();
  const image: WireRow = { entity: "media", id: media, seq: 2, data };
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a", media)), image], seq: 2 });
  await db.blobs.put({ id: media, blob: new Blob(["bytes"], { type: "image/png" }) });
  const files = await filesOf(db, text("a", media));
  await deletePost(db, POST, { segments: text("a", media), copies: [] });
  await restorePost(db, POST, text("a", media), files);
  await savePost(db, POST, text("a", media), text("a"));
  // The server has to see that the image was there before.
  expect(await takeBatch(db, 100)).toMatchObject([
    { type: "delete_post" },
    { base: text("a", media), segments: text("a") },
  ]);
});

test("an undo brings back the alt text of an image that arrived on the server without it", async () => {
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a"))], seq: 1 });
  const media = await attach(text("a"), (media) => text("a", media));
  await saveAltText(db, media, POST, "", "A pig");
  // The upload got through, but its answer did not.
  const data = storedImage();
  await finishPull(
    db,
    { since: 1 },
    { rows: [{ entity: "media", id: media, seq: 2, data }], seq: 2 },
  );
  const files = await filesOf(db, text("a", media));
  await deletePost(db, POST, { segments: text("a", media), copies: [] });
  expect(await nextUpload(db)).toBeUndefined();

  await restorePost(db, POST, text("a", media), files);
  expect((await shown())?.segments).toEqual(text("a", media));
  expect(view(await getRow(db, "media", media))?.alt_text).toBe("A pig");
});

test("an undo does not bring back an alt text that the user has cleared since", async () => {
  const media = newId();
  const image: WireRow = { entity: "media", id: media, seq: 2, data: storedImage("A pig") };
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a", media)), image], seq: 2 });
  await db.blobs.put({ id: media, blob: new Blob(["bytes"], { type: "image/png" }) });
  const copy = await startDraft(db, (await shown()) as Post);
  const files = await filesOf(db, text("a", media));
  await deletePost(db, POST, { segments: text("a", media), copies: [] });
  // A copy has the same image.
  await saveAltText(db, media, copy, "A pig", "");
  await restorePost(db, POST, text("a", media), files);
  expect(view(await getRow(db, "media", media))?.alt_text).toBe("");
});

test("an undo does not replace an alt text that is newer, also if an old version does not say whose it is", async () => {
  const media = newId();
  const image = (seq: number, alt_text: string): WireRow => {
    const { alt_source: _, ...data } = storedImage(alt_text);
    return { entity: "media", id: media, seq, data } as WireRow;
  };
  const rows = [wirePost(1, text("a", media)), image(2, "A pig")];
  await finishPull(db, { since: 0 }, { rows, seq: 2 });
  await db.blobs.put({ id: media, blob: new Blob(["bytes"], { type: "image/png" }) });
  const files = await filesOf(db, text("a", media));
  await deletePost(db, POST, { segments: text("a", media), copies: [] });
  await finishPull(db, { since: 2 }, { rows: [image(3, "A boar")], seq: 3 });
  await restorePost(db, POST, text("a", media), files);
  expect(view(await getRow(db, "media", media))?.alt_text).toBe("A boar");
});

test("a refused file is taken out of the post, and the words stay", async () => {
  const media = await attach([], (media) => text("Look", media));
  await saveAltText(db, media, POST, "", "A pig");
  await refuseUpload(db, media, "Not an image.");
  expect((await shown())?.segments).toEqual(text("Look"));
  const row = await getRow(db, "post", POST);
  expect(row?.news).toBe(row?.version);
  expect(await takeBatch(db, 100)).toMatchObject([{ segments: text("Look") }]);
  // Their ids can be from the same millisecond, so they have no order.
  const failures = await db.failures.toArray();
  expect(failures).toHaveLength(2);
  expect(failures).toContainEqual({
    id: expect.any(String),
    error: "Not an image.",
    change: expect.objectContaining({ type: "upload", name: "pig.png" }),
  });
  expect(failures).toContainEqual({
    id: expect.any(String),
    error: expect.any(String),
    change: expect.objectContaining({ type: "save_alt_text", text: "A pig" }),
  });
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

test("an image is removed after its alt text was sent, and names it", async () => {
  const media = newId();
  const data = storedImage("A pig");
  const image: WireRow = { entity: "media", id: media, seq: 2, data };
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a", media)), image], seq: 2 });
  await savePost(db, POST, text("a", media), text("ab", media));
  await saveAltText(db, media, POST, "A pig", "A boar");
  await savePost(db, POST, text("ab", media), text("ab"));
  expect(await takeBatch(db, 100)).toMatchObject([
    { type: "save_post", segments: text("ab", media), alt_texts: {} },
    { type: "save_alt_text", text: "A boar" },
    { type: "save_post", segments: text("ab"), alt_texts: { [media]: "A boar" } },
  ]);
});

test("an image that came back with an undo is removed after its alt text was sent", async () => {
  const media = newId();
  const data = storedImage();
  const image: WireRow = { entity: "media", id: media, seq: 2, data };
  const [one] = text("One") as [Segment];
  const two: Segment = { id: newId(), text: "Two", media_ids: [media] };
  await finishPull(db, { since: 0 }, { rows: [wirePost(3, [one]), image], seq: 3 });
  await restoreSegment(db, POST, two, 1, []);
  await saveAltText(db, media, POST, "", "A pig");
  await savePost(db, POST, [one, two], [one]);
  expect(await takeBatch(db, 100)).toMatchObject([
    { type: "save_post", segments: [one, two] },
    { type: "save_alt_text" },
    { type: "save_post", segments: [one] },
  ]);
});

test("nothing waits for the file of a draft that was deleted and came back", async () => {
  const media = newId();
  const data = storedImage();
  const image: WireRow = { entity: "media", id: media, seq: 2, data };
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a", media)), image], seq: 2 });
  const other = await attach(text("a", media), (other) => text("a", media, other));
  const both = text("a", media, other);
  const files = await filesOf(db, both);
  await deletePost(db, POST, { segments: both, copies: [] });
  await restorePost(db, POST, both, files);
  // The deletion says which alt text the user saw, so this has to come after it.
  await saveAltText(db, media, POST, "", "A pig");

  const batch = await takeBatch(db, 100);
  expect(batch).toMatchObject([
    { type: "save_post", segments: text("a", media) },
    { type: "delete_post" },
    { type: "save_post", base: text("a", media), segments: text("a", media) },
    { type: "save_alt_text" },
  ]);
  // If the answer is lost, the same goes out again.
  expect(await takeBatch(db, 100)).toMatchObject(batch);
  expect(await db.outbox.count()).toBe(6);

  await finishUpload(db, { entity: "media", id: other, seq: 3, data });
  expect((await takeBatch(db, 100)).slice(4)).toMatchObject([
    { base: text("a", media), segments: both },
  ]);
});

test("a change of another tab that does not know a file does not remove it", async () => {
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("Look"))], seq: 1 });
  const media = await attach(text("Look"), (media) => text("Look", media));
  await saveAltText(db, media, POST, "", "A pig");
  await savePost(db, POST, text("Look"), text("Look here"));
  const words = { base: text("Look"), segments: text("Look here") };
  expect(await takeBatch(db, 100)).toMatchObject([words]);

  const data = storedImage();
  await finishUpload(db, { entity: "media", id: media, seq: 2, data });
  expect(await takeBatch(db, 100)).toMatchObject([
    { base: text("Look"), segments: text("Look", media) },
    { type: "save_alt_text", text: "A pig" },
    words,
  ]);
});

test("a file that is removed again after other changes stays removed", async () => {
  const old = newId();
  const data = storedImage();
  const image: WireRow = { entity: "media", id: old, seq: 1, data };
  await finishPull(db, { since: 0 }, { rows: [image, wirePost(2, text("a", old))], seq: 2 });
  const media = await attach(text("a", old), (media) => text("a", old, media));
  // Alt texts keep the changes of the post apart.
  await saveAltText(db, old, POST, "", "A cow");
  await savePost(db, POST, text("a", old, media), text("a", media));
  await saveAltText(db, media, POST, "", "A pig");
  await savePost(db, POST, text("a", media), text("a"));
  await takeBatch(db, 100);
  for (const { change } of await db.outbox.toArray()) {
    expect(change.type === "save_post" ? change.segments : []).not.toEqual(text("a", media));
  }
  expect(await nextUpload(db)).toBeUndefined();
});

test("files of two tabs that do not know each other wait side by side", async () => {
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("Look"))], seq: 1 });
  const first = await attach(text("Look"), (media) => text("Look here", media));
  const second = await attach(text("Look"), (media) => text("Look", media));
  const batch = await takeBatch(db, 100);
  expect(batch).toMatchObject([{ base: text("Look"), segments: text("Look here") }]);
  const [id] = batch.map(({ id }) => id);
  await finishPush(db, { results: [accept(id ?? "")], rows: [wirePost(2, text("Look here"))] });
  // Otherwise the engine would never stop sending.
  expect(await takeBatch(db, 100)).toEqual([]);

  const data = storedImage();
  await finishUpload(db, { entity: "media", id: first, seq: 3, data });
  await finishUpload(db, { entity: "media", id: second, seq: 4, data });
  expect(await takeBatch(db, 100)).toMatchObject([
    { base: text("Look"), segments: text("Look", second) },
    { base: text("Look here"), segments: text("Look here", first) },
  ]);
});

test("a file stays removed when its upload finishes between two batches", async () => {
  const old = newId();
  const data = storedImage();
  const image: WireRow = { entity: "media", id: old, seq: 1, data };
  await finishPull(db, { since: 0 }, { rows: [image, wirePost(2, text("a", old))], seq: 2 });
  const media = await attach(text("a", old), (media) => text("a", old, media));
  await saveAltText(db, old, POST, "", "A cow");
  await savePost(db, POST, text("a", old, media), text("a", media));
  await saveAltText(db, media, POST, "", "A pig");
  await savePost(db, POST, text("a", media), text("a"));
  await takeBatch(db, 1);
  await finishUpload(db, { entity: "media", id: media, seq: 3, data });
  const batch = await takeBatch(db, 100);
  expect(batch.filter(({ type }) => type === "save_post").slice(1)).toMatchObject([
    { base: text("a", old), segments: text("a", media) },
    { base: text("a", media), segments: text("a") },
  ]);
});

test("each file that waits is added by one change", async () => {
  const first = await attach([], (media) => text("Look", media));
  const second = await attach(text("Look", first), (media) => text("Look", first, media));
  // A tab that does not know the second file.
  await savePost(db, POST, text("Look", first), text("Look here", first));
  await takeBatch(db, 100);
  const waiting = (await db.outbox.toArray()).filter(({ sent }) => !sent);
  const added = waiting.flatMap(({ change }) =>
    change.type === "save_post" ? [change.segments[0]?.media_ids] : [],
  );
  expect(added).toEqual([[second], [first]]);
});

test("words do not wait for a file while an image with a new alt text is removed", async () => {
  const media = newId();
  const data = storedImage();
  const image: WireRow = { entity: "media", id: media, seq: 2, data };
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a", media)), image], seq: 2 });
  const video = await attach(text("a", media), (video) => text("a", media, video));
  await saveAltText(db, media, POST, "", "A pig");
  await savePost(db, POST, text("a", media, video), text("a", video));
  await savePost(db, POST, text("a", video), text("a and more", video));
  expect(await takeBatch(db, 100)).toMatchObject([
    { type: "save_post", segments: text("a", media) },
    { type: "save_alt_text" },
    { type: "save_post", base: text("a", media), segments: text("a and more") },
  ]);
});

test("an alt text that changes after a deletion was undone does not change what the deletion saw", async () => {
  const media = newId();
  const data = storedImage();
  const image: WireRow = { entity: "media", id: media, seq: 2, data };
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a", media)), image], seq: 2 });
  await saveAltText(db, media, POST, "", "A pig");
  await deletePost(db, POST, { segments: text("a", media), copies: [] });
  await restorePost(db, POST, text("a", media), []);
  await saveAltText(db, media, POST, "A pig", "A boar");
  expect(await takeBatch(db, 100)).toMatchObject([
    { type: "save_alt_text", text: "A pig" },
    { type: "delete_post", alt_texts: { [media]: "A pig" } },
    { type: "save_post" },
    { type: "save_alt_text", base: "A pig", text: "A boar" },
  ]);
});

test("a video is not stored twice", async () => {
  const media = await attach([], (media) => text("Look", media));
  const data = { ...storedImage(), mime: "video/mp4" };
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
  await finishPull(
    db,
    { since: 0 },
    {
      rows: [{ ...row, data: { ...(row.data as Post), copies: [copy] } }],
      seq: 1,
    },
  );
  await savePost(db, POST, text("theirs"), text("mine"), [copy.id]);
  expect(await shown()).toMatchObject({ segments: text("mine"), copies: [] });
  expect(await takeBatch(db, 100)).toMatchObject([{ drop_copies: [copy.id] }]);
});

test("a copy that comes back does not wait for a file", async () => {
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("theirs"))], seq: 1 });
  await restoreCopies(db, POST, { id: newId(), of: SEGMENT, text: "mine" });
  const media = await attach(text("theirs"), (media) => text("theirs", media));
  expect(await takeBatch(db, 100)).toMatchObject([
    { segments: text("theirs"), add_copies: [{ text: "mine" }] },
  ]);
  const waiting = (await db.outbox.toArray()).map(({ change }) => change);
  expect(waiting.at(-1)).toMatchObject({ segments: text("theirs", media), add_copies: [] });
});

test("is not idle while an undo can still bring back a file", async () => {
  expect(await getPosition(db)).toMatchObject({ idle: true });
  await keepFilesOnServer(db, 10_000);
  expect(await getPosition(db)).toMatchObject({ idle: false });
  await keepFilesOnServer(db, -1);
  expect(await getPosition(db)).toMatchObject({ idle: true });
});

test("the answer to several changes of a post stores it once", async () => {
  await savePost(db, POST, [], text("a"));
  await takeBatch(db, 100);
  await savePost(db, POST, text("a"), text("ab"));
  const batch = await takeBatch(db, 100);
  const put = vi.spyOn(db.rows, "put");
  await finishPush(db, {
    results: batch.map(({ id }) => accept(id)),
    rows: [wirePost(2, text("ab"))],
  });
  expect(put).toHaveBeenCalledOnce();
});

test("a server that lost changes gets the texts of the AI, the settings, the people and the groups again", async () => {
  const [media, action, alice, bob, group] = [newId(), newId(), newId(), newId(), newId()];
  const person = { name: "Alice Rossi", texts: { x: "@alice" } };
  const rows: WireRow[] = [
    wirePost(1, text("a", media)),
    { entity: "media", id: media, seq: 2, data: storedImage("A pig", "ai") },
    { entity: "ai_action", id: action, seq: 3, data: { label: "Shout", position: 5 } },
    { entity: "ai_settings", id: AI_SETTINGS, seq: 4, data: { model: "claude/opus" } },
    { entity: "person", id: alice, seq: 5, data: person },
    { entity: "person", id: bob, seq: 6, data: null },
    { entity: "group", id: group, seq: 7, data: { name: "Bakery", channels: [X] } },
  ];
  await finishPull(db, { since: 0 }, { rows, seq: 7 });
  // Changed after that, so it is sent after that.
  await saveAiAction(db, action, { label: "Scream" });
  await savePerson(db, alice, { texts: { x: null } });
  await finishPull(db, { since: 7 }, { rows: [], seq: 0 });

  const batch = await takeBatch(db, 100);
  expect(batch.map(({ id, ...change }) => change).slice(1)).toEqual([
    { type: "save_alt_text", media, post: POST, base: "", text: "A pig", by_ai: true },
    { type: "save_ai_action", action, label: "Shout", position: 5 },
    { type: "save_ai_settings", model: "claude/opus" },
    { type: "save_person", person: alice, ...person, is_new: true },
    { type: "save_group", group, name: "Bakery", add: [X], is_new: true },
    { type: "save_ai_action", action, label: "Scream" },
    { type: "save_person", person: alice, texts: { x: null } },
  ]);
});

test("the texts for somebody change one by one, until they are removed", async () => {
  const alice = newId();
  const shown = async () => view(await getRow(db, "person", alice));
  const texts = { x: "@alice", linkedin: "Alice R." };
  await savePerson(db, alice, { name: "Alice", texts, is_new: true });
  await savePerson(db, alice, { texts: { x: null, bluesky: "@alice.example" } });
  expect(await shown()).toEqual({
    name: "Alice",
    texts: { linkedin: "Alice R.", bluesky: "@alice.example" },
  });
  await deletePerson(db, alice);
  expect(await loadPeople(db)).toEqual([]);
  const batch = await takeBatch(db, 100);
  const row: WireRow = { entity: "person", id: alice, seq: 3, data: null };
  await finishPush(db, { results: batch.map(({ id }) => accept(id)), rows: [row] });
  expect(await shown()).toBeNull();
});

test("the channels of a group change one by one, until it is removed", async () => {
  const [group, other] = [newId(), newId()];
  const shown = async () => view(await getRow(db, "group", group));
  await saveGroup(db, group, { name: "Bakery", add: [X], is_new: true });
  await saveGroup(db, group, { add: [other, X] });
  expect(await shown()).toEqual({ name: "Bakery", channels: [other, X] });
  await saveGroup(db, group, { name: "My own", remove: [X] });
  expect(await shown()).toEqual({ name: "My own", channels: [other] });
  await deleteGroup(db, group);
  expect(await loadGroups(db)).toEqual([]);
  const batch = await takeBatch(db, 100);
  const row: WireRow = { entity: "group", id: group, seq: 3, data: null };
  await finishPush(db, { results: batch.map(({ id }) => accept(id)), rows: [row] });
  expect(await shown()).toBeNull();
});

test("a button that was reset is empty until the server has forgotten it", async () => {
  const action = newId();
  const shown = async () => view(await getRow(db, "ai_action", action));
  await saveAiAction(db, action, { label: "Shout", position: 5 });
  await saveAiAction(db, action, { label: "Scream" });
  expect(await shown()).toEqual({ label: "Scream", position: 5 });
  await resetAiAction(db, action);
  expect(await shown()).toEqual({});
  const batch = await takeBatch(db, 100);
  const row: WireRow = { entity: "ai_action", id: action, seq: 3, data: null };
  await finishPush(db, { results: batch.map(({ id }) => accept(id)), rows: [row] });
  expect(await shown()).toBeNull();
});

test("the AI settings change one by one", async () => {
  await saveAiSettings(db, { model: "claude/opus" });
  await saveAiSettings(db, { describe_images: false });
  const settings = view(await getRow(db, "ai_settings", AI_SETTINGS));
  expect(settings).toEqual({ model: "claude/opus", describe_images: false });
});

async function postingTimes() {
  return view(await getRow(db, "posting_times", POSTING_TIMES))?.times;
}

function wireTimes(seq: number, times: Times): WireRow<"posting_times"> {
  return { entity: "posting_times", id: POSTING_TIMES, seq, data: { times } };
}

test("the posting times change day by day, and a time without days is gone", async () => {
  await savePostingTimes(db, { add: { "09:00": [1, 2] } });
  await savePostingTimes(db, { add: { "09:00": [7, 2], "18:30": [6] }, remove: { "09:00": [1] } });
  expect(await postingTimes()).toEqual({ "09:00": [2, 7], "18:30": [6] });
  await savePostingTimes(db, { remove: { "09:00": [2, 7], "12:00": [1] } });
  expect(await postingTimes()).toEqual({ "18:30": [6] });

  // The server puts them together with those of another device.
  const batch = await takeBatch(db, 100);
  const rows = [wireTimes(5, { "10:00": [1], "18:30": [6] })];
  await finishPush(db, { results: batch.map(({ id }) => accept(id)), rows });
  expect(await postingTimes()).toEqual({ "10:00": [1], "18:30": [6] });
});

test("a refused posting time goes away, also if the AI settings were sent with it", async () => {
  await finishPull(db, { since: 0 }, { rows: [wireTimes(5, { "09:00": [1] })], seq: 5 });
  await savePostingTimes(db, { add: { "24:00": [1] } });
  await saveAiSettings(db, { model: "claude/opus" });
  const [times, ai] = (await takeBatch(db, 100)).map(({ id }) => id) as [string, string];
  const settings = { model: "claude/opus" };
  await finishPush(db, {
    results: [{ id: times, error: "No such time." }, accept(ai)],
    // This browser has pulled a newer version of the times in the meantime.
    rows: [wireTimes(4, {}), { entity: "ai_settings", id: AI_SETTINGS, seq: 6, data: settings }],
  });
  expect(await postingTimes()).toEqual({ "09:00": [1] });
  expect(view(await getRow(db, "ai_settings", AI_SETTINGS))).toEqual(settings);
});

test("who agreed to lose the AI settings was not asked about the posting times", async () => {
  await saveAiSettings(db, { model: "claude/opus" });
  const asked = await unsavedChanges(db);
  await savePostingTimes(db, { add: { "09:00": [1] } });
  expect(await wipe(db, asked)).toBe(false);
  expect(await postingTimes()).toEqual({ "09:00": [1] });
});

test("a server that lost changes gets the posting times again", async () => {
  await finishPull(db, { since: 0 }, { rows: [wireTimes(4, { "09:00": [1] })], seq: 4 });
  await savePostingTimes(db, { remove: { "09:00": [1] } });
  await finishPull(db, { since: 4 }, { rows: [], seq: 0 });
  const batch = await takeBatch(db, 100);
  expect(batch.map(({ id, ...change }) => change)).toEqual([
    { type: "save_posting_times", add: { "09:00": [1] }, remove: {} },
    { type: "save_posting_times", add: {}, remove: { "09:00": [1] } },
  ]);
});

test("an undo does not claim the text of the AI for the user", async () => {
  const media = newId();
  const data = storedImage("A pig", "ai");
  const row: WireRow = { entity: "media", id: media, seq: 2, data };
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a", media)), row], seq: 2 });
  await db.blobs.put({ id: media, blob: new Blob(["bytes"], { type: "image/png" }) });
  expect(await filesOf(db, text("a", media))).toMatchObject([{ id: media, alt_text: "" }]);
});

test("an undo prefers the text of the user to one that the AI wrote in the meantime", async () => {
  const media = await attach([], (media) => text("a", media));
  await saveAltText(db, media, POST, "", "My pig");
  const files = await filesOf(db, text("a", media));
  // The file reached the server, but this browser did not get the answer before the undo.
  const row: WireRow = { entity: "media", id: media, seq: 2, data: storedImage("A pig", "ai") };
  await db.outbox.clear();
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a", media)), row], seq: 2 });
  await restorePost(db, POST, text("a", media), files);
  expect(view(await getRow(db, "media", media))).toMatchObject({ alt_text: "My pig" });
});

test("what the user writes does not become part of a text of the AI that is sent again", async () => {
  const media = newId();
  const row: WireRow = { entity: "media", id: media, seq: 2, data: storedImage("A pig", "ai") };
  await finishPull(db, { since: 0 }, { rows: [wirePost(1, text("a", media)), row], seq: 2 });
  await finishPull(db, { since: 2 }, { rows: [], seq: 0 });
  await saveAltText(db, media, POST, "A pig", "My pig");
  const batch = await takeBatch(db, 100);
  expect(batch.map(({ id, ...change }) => change).slice(1)).toEqual([
    { type: "save_alt_text", media, post: POST, base: "", text: "A pig", by_ai: true },
    { type: "save_alt_text", media, post: POST, base: "A pig", text: "My pig" },
  ]);
});

test("an edit of a post counts at once, and never moves its time back", async () => {
  onTestFinished(() => void vi.useRealTimers());
  const at = (seconds: number) => vi.useFakeTimers({ toFake: ["Date"], now: seconds * 1000 });
  const data = { ...NO_CHANNELS, segments: text("a"), copies: [], edited_at: 2_000 };
  const row = { entity: "post", id: POST, seq: 1, data: { ...data, deleted_at: null } } as const;
  await finishPull(db, { since: 0 }, { rows: [row], seq: 1 });
  const edited = async () => (await shown())?.edited_at;

  // The clock of this device is behind that of the server.
  at(1_000);
  await savePost(db, POST, text("a"), text("ab"));
  expect(await edited()).toBe(2_000);
  at(3_000);
  await addChannel(db, POST, newId(), { title: "Pigs" });
  expect(await edited()).toBe(3_000);
  // To delete a draft and to bring it back is no edit.
  at(4_000);
  await deletePost(db, POST, { segments: text("ab"), copies: [] });
  await restorePost(db, POST, text("ab"), []);
  expect(await edited()).toBe(3_000);
});

test("knows whether a version of a post brought something from elsewhere", async () => {
  const channel = newId();
  const change = (settings: Settings) => saveSettings(db, POST, channel, { settings });
  const row = async () => (await getRow(db, "post", POST)) as Row<"post">;
  const isNews = async () => (await row()).news === (await row()).version;
  const answer = async (seq: number, settings: Settings, words = "a") => {
    const variants = { [channel]: { segments: null, settings, reminder: null } };
    const data = { ...NO_CHANNELS, segments: text(words), copies: [], deleted_at: null, variants };
    const results = sent.map(({ id }) => accept(id));
    const rows = [{ entity: "post", id: POST, seq, data: { ...data, origin: null } } as WireRow];
    await finishPush(db, { results, rows });
  };
  await savePost(db, POST, [], text("a"));
  await change({ title: "Pigs" });
  let sent = await takeBatch(db, 100);
  await change({ level: "none" });
  // The user has typed more since then, and the server only knows the beginning.
  await answer(1, { title: "Pigs" });
  expect(await isNews()).toBe(false);
  sent = await takeBatch(db, 100);
  // The server has an order of its own.
  await answer(2, { level: "none", title: "Pigs" });
  expect(await row()).toMatchObject({ seq: 2, local: null });
  expect(await isNews()).toBe(false);

  await savePost(db, POST, text("a"), text("a b"));
  sent = await takeBatch(db, 100);
  await answer(3, { level: "all", title: "Pigs" }, "a b");
  expect(await isNews()).toBe(true);
  // What the user does after that is no news, but it does not hide what was.
  const { news } = await row();
  await change({ title: "Cows" });
  expect(await row()).toMatchObject({ news });
  expect(await isNews()).toBe(false);
});
