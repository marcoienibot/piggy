// @vitest-environment node
import { afterEach, beforeEach, expect, test } from "vitest";
import { channelLike, deliveryLike } from "../publish/testing";
import { storedImage } from "../testing";
import {
  Db,
  getRow,
  NO_CHANNELS,
  type Post,
  type Publish,
  type Segment,
  view,
  type WireRow,
} from "./db";
import { newId } from "./ids";
import {
  addChannel,
  deletePost,
  filesOf,
  publish,
  removeChannel,
  resolveDelivery,
  restorePost,
  restoreSegment,
  saveAltText,
  savePost,
  saveSettings,
  saveVariant,
  unschedule,
} from "./mutations";
import {
  finishPull,
  finishPush,
  finishUpload,
  nextUpload,
  refuseUpload,
  takeBatch,
} from "./outbox";

let db: Db;

beforeEach(() => {
  db = new Db(newId(), () => {});
});
afterEach(() => db.delete());

const [POST, X, LINKEDIN] = [newId(), newId(), newId()];
const [SEGMENT, OWN] = [newId(), newId()];

function text(text: string, ...media_ids: string[]): Segment[] {
  return [{ id: SEGMENT, text, media_ids }];
}

function ownText(text: string, ...media_ids: string[]): Segment[] {
  return [{ id: OWN, text, media_ids }];
}

async function shown() {
  return view(await getRow(db, "post", POST));
}

async function changes() {
  return (await db.outbox.orderBy("n").toArray()).map(({ change }) => change);
}

const typesOf = (changes: { type: string }[]) => changes.map(({ type }) => type);

async function storeFile() {
  const id = newId();
  const file = new File(["bytes"], "pig.png", { type: "image/png" });
  await db.blobs.put({ id, blob: file, name: file.name });
  return id;
}

function wireMedia(id: string, seq: number): WireRow<"media"> {
  return { entity: "media", id, seq, data: storedImage() };
}

/** The server takes over whatever a batch has. */
async function sendAll() {
  const batch = await takeBatch(db, 100);
  await finishPush(db, { results: batch.map(({ id }) => ({ id, error: null })), rows: [] });
  return batch;
}

/** What the last `publish` is known as. */
async function lastRequest() {
  return (await changes()).findLast(({ type }) => type === "publish")?.id ?? "";
}

function publishNow(channels: string[], segments: Segment[], at: number | null = null) {
  const content = segments.map(({ id, text, media_ids }) => ({
    id,
    text,
    media: media_ids.map((id) => ({ id, alt_text: "" })),
  }));
  return publish(db, POST, {
    at,
    deliveries: channels.map((channel) => ({
      channel,
      segments: content,
      settings: {},
      reminder: false,
    })),
  });
}

test("a post from before there were channels has none", async () => {
  const data = { segments: text("Old"), copies: [], deleted_at: null } as unknown as Post;
  await finishPull(
    db,
    { since: 0 },
    { rows: [{ entity: "post", id: POST, seq: 1, data }], seq: 1 },
  );
  expect(await shown()).toMatchObject({ channels: [], variants: {} });

  await savePost(db, POST, text("Old"), text("New"));
  expect(await shown()).toMatchObject({ channels: [], variants: {}, segments: text("New") });
});

test("the first channel of a new draft creates the draft, with its settings", async () => {
  await addChannel(db, POST, X, { type: "post" });
  expect(await changes()).toMatchObject([
    { type: "save_post", base: [], segments: [{ text: "" }] },
    { type: "save_channels", add: [X], remove: [] },
    { type: "save_settings", channel: X, settings: { type: "post" } },
  ]);
  expect(await shown()).toMatchObject({
    channels: [X],
    variants: { [X]: { segments: null, settings: { type: "post" }, reminder: null } },
  });
});

test("a channel that comes back keeps what was written for it", async () => {
  await savePost(db, POST, [], text("a"));
  await addChannel(db, POST, X, { type: "post" });
  await saveSettings(db, POST, X, { settings: { type: "story" } });
  await removeChannel(db, POST, X);
  expect(await shown()).toMatchObject({ channels: [] });
  await addChannel(db, POST, X, { type: "post" });
  expect((await shown())?.variants[X]?.settings).toEqual({ type: "story" });
});

test("changes of channels and settings are collected until they are sent", async () => {
  await savePost(db, POST, [], text("a"));
  await addChannel(db, POST, X, {});
  await addChannel(db, POST, LINKEDIN, {});
  await removeChannel(db, POST, X);
  await saveSettings(db, POST, LINKEDIN, { settings: { title: "T", type: "post" } });
  await saveSettings(db, POST, LINKEDIN, { settings: { title: null }, reminder: true });
  expect(await changes()).toMatchObject([
    { type: "save_post" },
    { type: "save_channels", add: [LINKEDIN], remove: [X] },
    { type: "save_settings", settings: { title: null, type: "post" }, reminder: true },
  ]);
  expect(await shown()).toMatchObject({
    channels: [LINKEDIN],
    variants: { [LINKEDIN]: { settings: { type: "post" }, reminder: true } },
  });

  await takeBatch(db, 100);
  await saveSettings(db, POST, LINKEDIN, { settings: { type: "story" } });
  expect((await changes()).at(-1)).toMatchObject({ settings: { type: "story" } });
  expect(await changes()).toHaveLength(4);
});

test("the text of a channel is collected on its own", async () => {
  await savePost(db, POST, [], text("a"));
  await saveVariant(db, POST, X, null, ownText("ab"));
  await saveVariant(db, POST, X, ownText("ab"), ownText("abc"));
  await saveVariant(db, POST, LINKEDIN, null, [{ id: newId(), text: "other", media_ids: [] }]);
  expect(await changes()).toMatchObject([
    { type: "save_post", segments: text("a") },
    { type: "save_variant", channel: X, base: null, segments: ownText("abc") },
    { type: "save_variant", channel: LINKEDIN, base: null },
  ]);
  await sendAll();
  await saveVariant(db, POST, X, ownText("abc"), null);
  expect(await changes()).toMatchObject([{ channel: X, base: ownText("abc"), segments: null }]);
  expect((await shown())?.variants[X]?.segments).toBeNull();
});

test("the text of a channel goes without its files first, too", async () => {
  await savePost(db, POST, [], text("a"));
  const media = await storeFile();
  await saveVariant(db, POST, X, null, ownText("a", media));
  expect(await takeBatch(db, 100)).toMatchObject([
    { type: "save_post" },
    { type: "save_variant", base: null, segments: ownText("a") },
  ]);
  expect((await changes()).at(-1)).toMatchObject({
    type: "save_variant",
    base: ownText("a"),
    segments: ownText("a", media),
  });
  expect(await nextUpload(db)).toMatchObject({ id: media });
});

test("a file that the server refuses goes away from every channel", async () => {
  const media = await storeFile();
  await savePost(db, POST, [], text("a", media));
  await saveVariant(db, POST, X, null, ownText("b", media));
  await refuseUpload(db, media, "It is broken.");
  expect(await shown()).toMatchObject({
    segments: text("a"),
    variants: { [X]: { segments: ownText("b") } },
  });
  expect(await sendAll()).toMatchObject([{ segments: text("a") }, { segments: ownText("b") }]);
  expect(await db.outbox.count()).toBe(0);
});

test("nothing is published before the server has every file of it", async () => {
  const media = await storeFile();
  await savePost(db, POST, [], text("a", media));
  await saveAltText(db, media, POST, "", "A pig");
  await addChannel(db, POST, X, {});
  await publishNow([X], text("a", media));
  expect(typesOf(await sendAll())).toEqual(["save_post", "save_channels"]);
  expect(await sendAll()).toEqual([]);

  await finishUpload(db, wireMedia(media, 3));
  expect(await sendAll()).toMatchObject([
    { type: "save_alt_text", text: "A pig" },
    { type: "save_post", base: text("a"), segments: text("a", media) },
    { type: "publish" },
  ]);
});

test("a post waits for a file that only another channel gets, and other posts do not wait", async () => {
  const media = await storeFile();
  await savePost(db, POST, [], text("a"));
  await saveVariant(db, POST, LINKEDIN, null, ownText("b", media));
  await publishNow([X], text("a"));
  const other = newId();
  await savePost(db, other, [], text("other"));
  // Otherwise the server would compare it with a post that is not complete.
  expect(typesOf(await sendAll())).toEqual(["save_post", "save_variant", "save_post"]);
  await finishUpload(db, wireMedia(media, 3));
  expect(typesOf(await sendAll())).toEqual(["save_variant", "publish"]);
});

test("a post waits for the files of two texts", async () => {
  const [shared, own] = [await storeFile(), await storeFile()];
  await savePost(db, POST, [], text("a", shared));
  await saveVariant(db, POST, LINKEDIN, null, ownText("b", own));
  await publishNow([X], text("a", shared));
  await publishNow([LINKEDIN], ownText("b", own));
  await saveSettings(db, POST, X, { reminder: true });
  expect(typesOf(await sendAll())).toEqual(["save_post", "save_variant"]);
  await finishUpload(db, wireMedia(shared, 3));
  await finishUpload(db, wireMedia(own, 4));
  expect(await sendAll()).toMatchObject([
    { type: "save_post", segments: text("a", shared) },
    { type: "save_variant", segments: ownText("b", own) },
    { type: "publish", deliveries: [{ channel: X }] },
    { type: "publish", deliveries: [{ channel: LINKEDIN }] },
    { type: "save_settings" },
  ]);
});

test("what is written after publishing is sent after it", async () => {
  const media = await storeFile();
  await savePost(db, POST, [], text("a", media));
  await publishNow([X], text("a", media));
  await savePost(db, POST, text("a", media), text("b", media));
  expect(await sendAll()).toMatchObject([{ segments: text("a") }]);
  await finishUpload(db, wireMedia(media, 3));
  expect(await sendAll()).toMatchObject([
    { type: "save_post", segments: text("a", media) },
    { type: "publish" },
    { type: "save_post", segments: text("b", media) },
  ]);
});

test("an alt text does not change behind the back of what is published", async () => {
  const media = await storeFile();
  await savePost(db, POST, [], text("a", media));
  await finishUpload(db, wireMedia(media, 3));
  await saveAltText(db, media, POST, "", "A pig");
  await publishNow([X], text("a", media));
  await saveAltText(db, media, POST, "A pig", "A cow");
  expect(typesOf(await changes())).toEqual([
    "save_post",
    "save_alt_text",
    "publish",
    "save_alt_text",
  ]);
});

test("a post whose file is refused is not published, and the user is told", async () => {
  const media = await storeFile();
  await savePost(db, POST, [], text("a", media));
  await publishNow([X], text("a", media));
  await sendAll();
  await refuseUpload(db, media, "It is broken.");
  expect(typesOf(await sendAll())).not.toContain("publish");
  const failures = await db.failures.toArray();
  expect(typesOf(failures.map(({ change }) => change)).sort()).toEqual(["publish", "upload"]);
});

test("a post that was not sent yet can be taken back without the server", async () => {
  await savePost(db, POST, [], text("a"));
  await publishNow([X, LINKEDIN], text("a"));
  const request = await lastRequest();
  expect(await unschedule(db, POST, [{ channel: X, request }])).toEqual([]);
  expect(await changes()).toMatchObject([
    { type: "save_post" },
    { type: "publish", deliveries: [{ channel: LINKEDIN }] },
  ]);
  expect(await unschedule(db, POST, [{ channel: LINKEDIN, request }])).toEqual([]);
  expect(typesOf(await changes())).toEqual(["save_post"]);
});

test("taking back the last thing that waits shows the version of the server", async () => {
  const media = await storeFile();
  await savePost(db, POST, [], text("a"));
  await publishNow([X], text("a", media));
  const [change] = await takeBatch(db, 1);
  const data = { ...NO_CHANNELS, segments: text("merged"), copies: [], deleted_at: null };
  await finishPush(db, {
    results: [{ id: change?.id ?? "", error: null }],
    rows: [{ entity: "post", id: POST, seq: 1, data }],
  });
  expect((await shown())?.segments).toEqual(text("a"));
  await unschedule(db, POST, [{ channel: X, request: await lastRequest() }]);
  expect((await shown())?.segments).toEqual(text("merged"));
});

test("the server has to take back what it may have already", async () => {
  await savePost(db, POST, [], text("a"));
  await publishNow([X], text("a"));
  await takeBatch(db, 100);
  // The answer is lost. The post may be on its way to X.
  const asked = { channel: X, request: await lastRequest() };
  expect(await unschedule(db, POST, [asked])).toEqual([asked]);
  expect((await changes()).slice(1)).toMatchObject([
    { type: "publish", deliveries: [{ channel: X }] },
    { type: "unschedule", deliveries: [asked] },
  ]);
});

test("an answer of the user is about the request that they saw, not about a newer one", async () => {
  const old = { channel: X, request: newId() };
  await savePost(db, POST, [], text("a"));
  await publishNow([X], text("a"));
  expect(await unschedule(db, POST, [old])).toEqual([old]);
  await resolveDelivery(db, POST, old, true);
  expect((await changes()).slice(1)).toMatchObject([
    { type: "publish", deliveries: [{ channel: X }] },
    { type: "unschedule", deliveries: [old] },
    { type: "resolve_delivery", ...old, published: true },
  ]);
});

test("the server learns which changes it may have already", async () => {
  await savePost(db, POST, [], text("a"));
  await publishNow([X], text("a"));
  const batch = await takeBatch(db, 100);
  expect(batch.some((change) => "resent" in change)).toBe(false);
  await saveSettings(db, POST, X, { reminder: true });

  const again = await takeBatch(db, 100);
  expect(again.map(({ type, resent }) => [type, resent])).toEqual([
    ["save_post", true],
    ["publish", true],
    ["save_settings", undefined],
  ]);
});

test("a deletion says which texts of single channels the user saw", async () => {
  const media = await storeFile();
  await savePost(db, POST, [], text("a"));
  await saveVariant(db, POST, X, null, ownText("b", media));
  await saveSettings(db, POST, LINKEDIN, { settings: { type: "post" } });
  await saveAltText(db, media, POST, "", "A pig");
  await finishUpload(db, wireMedia(media, 3));
  await deletePost(db, POST, (await shown()) as Post);
  expect((await changes()).at(-1)).toMatchObject({
    type: "delete_post",
    variants: { [X]: ownText("b", media) },
    alt_texts: { [media]: "A pig" },
  });
});

test("an undo brings back the files that only a channel had", async () => {
  const [media, own] = [await storeFile(), await storeFile()];
  await savePost(db, POST, [], text("a", media));
  await saveVariant(db, POST, X, null, ownText("b", own));
  await saveAltText(db, own, POST, "", "A pig");
  const before = await shown();
  const files = await filesOf(db, [...text("a", media), ...ownText("b", own)]);
  await deletePost(db, POST, { segments: text("a", media), copies: [] });
  await sendAll();
  expect(await db.blobs.count()).toBe(0);

  await restorePost(db, POST, text("a", media), files, before?.variants);
  expect(await shown()).toEqual(before);
  expect(view(await getRow(db, "media", own))).toMatchObject({ alt_text: "A pig" });
  expect(await nextUpload(db)).toMatchObject({ id: media });
  expect(await nextUpload(db, new Set([media]))).toMatchObject({ id: own });
});

test("a post of a thread comes back in the channel that it was removed from", async () => {
  const [first, second] = [...ownText("one"), { id: newId(), text: "two", media_ids: [] }];
  await savePost(db, POST, [], text("a"));
  await saveVariant(db, POST, X, null, [first, second] as Segment[]);
  await saveVariant(db, POST, X, [first, second] as Segment[], [first] as Segment[]);
  await restoreSegment(db, POST, second as Segment, 1, [], X);
  expect(await shown()).toMatchObject({
    segments: text("a"),
    variants: { [X]: { segments: [first, second] } },
  });
});

test("a server that lost everything gets channels, texts, settings and what is published", async () => {
  const known = { remote_id: "post-1", key: newId(), doubt: { submitted_at: 1 } };
  const delivery = deliveryLike({ post: POST, channel: X, ...known });
  const variants = {
    [X]: { segments: ownText("own"), settings: { type: "post" }, reminder: true },
    [LINKEDIN]: { segments: null, settings: {}, reminder: null },
  };
  const data = { segments: text("a"), copies: [], deleted_at: null, channels: [X], variants };
  const [live, failed] = [newId(), newId()];
  const rows: WireRow[] = [
    { entity: "post", id: POST, seq: 5, data },
    { entity: "delivery", id: live, seq: 6, data: delivery },
    { entity: "delivery", id: failed, seq: 7, data: { ...delivery, state: "failed" } },
  ];
  await finishPull(db, { since: 0 }, { rows, seq: 7 });
  await publishNow([LINKEDIN], text("a"));
  await finishPull(db, { since: 7 }, { rows: [], seq: 2 });

  const sent = await sendAll();
  expect(sent).toMatchObject([
    { type: "save_post", base: [], segments: text("a") },
    { type: "save_channels", add: [X] },
    { type: "save_variant", channel: X, base: null, segments: ownText("own") },
    { type: "save_settings", channel: X, settings: { type: "post" }, reminder: true },
    { type: "restore_delivery", delivery: { id: live, ...delivery } },
    { type: "publish" },
  ]);
  // The server did not send them again, so it does not have them.
  expect(await getRow(db, "delivery", live)).toBeUndefined();
  expect(await getRow(db, "delivery", failed)).toBeUndefined();
});

test("a server hears that a post that Piggy publishes itself must not go out any more", async () => {
  const [canceled, failed] = [newId(), newId()];
  const delivery = deliveryLike({ post: POST, channel: X });
  const rows: WireRow[] = [
    { entity: "channel", id: X, seq: 1, data: channelLike({ service: "direct" }) },
    { entity: "delivery", id: canceled, seq: 2, data: { ...delivery, state: "canceled" } },
    { entity: "delivery", id: failed, seq: 3, data: { ...delivery, state: "failed" } },
  ];
  await finishPull(db, { since: 0 }, { rows, seq: 3 });
  // It could be waiting for its time in the backup.
  await finishPull(db, { since: 3 }, { rows: [], seq: 1 });
  const states = (await sendAll()).map((change) =>
    change.type === "restore_delivery" ? change.delivery.state : change.type,
  );
  expect(states.sort()).toEqual(["canceled", "failed"]);
  expect(await getRow(db, "channel", X)).toBeUndefined();
});

test("a server that lost a publish without an answer does not get it again", async () => {
  await savePost(db, POST, [], text("a"));
  await publishNow([X], text("a"));
  await takeBatch(db, 100);
  const { id: request, requested_at } = (await changes())[1] as { id: string } & Publish;
  await finishPull(db, { since: 0, seen: 5 }, { rows: [], seq: 2 });
  // It may have been published. The server looks, instead of publishing it twice.
  const last = (await changes()).at(-1);
  expect(last).not.toHaveProperty("delivery.key");
  expect(last).toMatchObject({
    type: "restore_delivery",
    delivery: {
      post: POST,
      channel: X,
      request,
      state: "unknown",
      requested_at: Math.floor(requested_at / 1000),
      content: { segments: [{ text: "a" }], settings: {} },
    },
  });
  expect(typesOf(await changes())).not.toContain("publish");
});

test("a schedule without an answer goes on if Piggy publishes it, because it cannot be out yet", async () => {
  const data = channelLike({ service: "direct" });
  await finishPull(
    db,
    { since: 0 },
    { rows: [{ entity: "channel", id: X, seq: 1, data }], seq: 1 },
  );
  await savePost(db, POST, [], text("a"));
  const at = Math.floor(Date.now() / 1000) + 3600;
  await publishNow([X, LINKEDIN], text("a"), at);
  await takeBatch(db, 100);
  await finishPull(db, { since: 1, seen: 5 }, { rows: [], seq: 0 });
  const restored = (await changes()).filter((change) => change.type === "restore_delivery");
  expect(restored.map(({ delivery }) => delivery)).toMatchObject([
    { channel: X, state: "pending", due_at: at, check_at: at },
    // Buffer or Postiz can have this one.
    { channel: LINKEDIN, state: "unknown", due_at: at },
  ]);
  expect(restored[0]).not.toHaveProperty("delivery.key");
});

test("a second tap does not publish twice", async () => {
  await savePost(db, POST, [], text("a"));
  await publishNow([X], text("a"));
  await publishNow([X, LINKEDIN], text("a"));
  const published = (await changes()).filter((change) => change.type === "publish");
  expect(published.map(({ deliveries }) => deliveries.map(({ channel }) => channel))).toEqual([
    [X],
    [LINKEDIN],
  ]);
});
