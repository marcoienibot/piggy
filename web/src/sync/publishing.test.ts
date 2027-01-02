// @vitest-environment node
import { afterEach, beforeEach, expect, test } from "vitest";
import { progressOf } from "../publish/progress";
import { channelLike, deliveryLike } from "../publish/testing";
import { storedImage } from "../testing";
import {
  type Asked,
  Db,
  getRow,
  NO_CHANNELS,
  type Post,
  type Publish,
  type ResolveDelivery,
  type Segment,
  view,
  type WireRow,
} from "./db";
import { newId } from "./ids";
import {
  addChannel,
  addChannels,
  deletePost,
  filesOf,
  joinSegments,
  publish,
  removeChannel,
  reschedule,
  resolveDelivery,
  restorePost,
  restoreSegment,
  saveAltText,
  savePerson,
  savePost,
  saveSettings,
  saveVariant,
  startDraft,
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

function publishNow(
  channels: string[],
  segments: Segment[],
  at: number | null = null,
  post = POST,
) {
  const content = segments.map(({ id, text, media_ids }) => ({
    id,
    text,
    media: media_ids.map((id) => ({ id, alt_text: "" })),
  }));
  return publish(db, post, {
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
    { type: "save_post", base: [{ id: POST, text: "" }], segments: [{ id: POST, text: "" }] },
    { type: "save_channels", add: [X], remove: [] },
    { type: "save_settings", channel: X, settings: { type: "post" } },
  ]);
  expect(await shown()).toMatchObject({
    channels: [X],
    variants: { [X]: { segments: null, settings: { type: "post" }, reminder: null } },
  });
});

test("several channels are added together or not at all", async () => {
  // Nothing can store a function.
  const broken = { title: () => {} };
  await expect(
    addChannels(db, POST, [
      [X, {}],
      [LINKEDIN, broken],
    ]),
  ).rejects.toThrow();
  expect(await shown()).toBeNull();
  await addChannels(db, POST, [
    [X, {}],
    [LINKEDIN, { type: "post" }],
  ]);
  expect(await shown()).toMatchObject({
    channels: [X, LINKEDIN],
    variants: { [LINKEDIN]: { settings: { type: "post" } } },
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

test("the address book does not change behind the back of what is published", async () => {
  const media = await storeFile();
  await savePost(db, POST, [], text("a", media));
  await publishNow([X], text("a", media));
  await savePerson(db, newId(), { texts: { x: "@alice" } });
  const other = newId();
  await savePost(db, other, [], text("b"));
  const segments = [{ id: SEGMENT, text: "b", media: [] }];
  const deliveries = [{ channel: X, segments, settings: {}, reminder: false }];
  await publish(db, other, { at: null, deliveries });
  expect(typesOf(await sendAll())).toEqual(["save_post", "save_post"]);
  expect(await sendAll()).toEqual([]);
  await finishUpload(db, wireMedia(media, 3));
  expect(await sendAll()).toMatchObject([
    { type: "save_post", segments: text("a", media) },
    { type: "publish", post: POST },
    { type: "save_person" },
    { type: "publish", post: other },
  ]);
});

test("a file is added after the text of its post, also if the server has not answered yet", async () => {
  const [first, second] = [await storeFile(), await storeFile()];
  await savePost(db, POST, [], text("a", first));
  await publishNow([X], text("a", first));
  await savePost(db, newId(), [], text("b", second));
  const batch = await takeBatch(db, 100);
  expect(batch).toMatchObject([{ segments: text("a") }, { segments: text("b") }]);
  await finishUpload(db, wireMedia(second, 3));
  expect(await takeBatch(db, 100)).toMatchObject([
    ...batch,
    { base: text("b"), segments: text("b", second) },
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

test("an alt text is still collected behind a post that is published without the image", async () => {
  const media = newId();
  await finishPull(db, { since: 0 }, { rows: [wireMedia(media, 1)], seq: 1 });
  await savePost(db, POST, [], text("a", media));
  await saveAltText(db, media, POST, "", "A pig");
  await publishNow([X], text("b"), null, newId());
  await saveAltText(db, media, POST, "A pig", "A pig.");
  expect((await changes()).filter(({ type }) => type === "save_alt_text")).toMatchObject([
    { base: "", text: "A pig." },
  ]);
});

test("an alt text that changes in a copy does not change behind the back of the other post", async () => {
  const media = await storeFile();
  await savePost(db, POST, [], text("a", media));
  await finishUpload(db, wireMedia(media, 3));
  await saveAltText(db, media, POST, "", "A pig");
  await publishNow([X], text("a", media));
  const copy = await startDraft(db, { ...NO_CHANNELS, segments: text("a", media) });
  await saveAltText(db, media, copy, "A pig", "A cow");
  expect((await changes()).filter(({ type }) => type === "save_alt_text")).toMatchObject([
    { post: POST, text: "A pig" },
    { post: copy, text: "A cow" },
  ]);
});

test("an alt text does not change behind the back of a copy that is published", async () => {
  const media = newId();
  await finishPull(db, { since: 0 }, { rows: [wireMedia(media, 1)], seq: 1 });
  await savePost(db, POST, [], text("a", media));
  await saveAltText(db, media, POST, "", "A pig");
  const copy = await startDraft(db, { ...NO_CHANNELS, segments: text("a", media) });
  await publishNow([X], text("a", media), null, copy);
  await saveAltText(db, media, POST, "A pig", "A cow");
  expect((await changes()).filter(({ type }) => type === "save_alt_text")).toMatchObject([
    { post: POST, text: "A pig" },
    { post: POST, text: "A cow" },
  ]);
});

test("an alt text that changes in a copy does not depend on whether the other post keeps the image", async () => {
  const media = newId();
  await finishPull(db, { since: 0 }, { rows: [wireMedia(media, 1)], seq: 1 });
  await savePost(db, POST, [], text("a", media));
  await saveAltText(db, media, POST, "", "A pig");
  const copy = await startDraft(db, { ...NO_CHANNELS, segments: ownText("a", media) });
  await saveAltText(db, media, copy, "A pig", "A cow");
  await saveAltText(db, media, copy, "A cow", "A cow.");
  expect((await changes()).filter(({ type }) => type === "save_alt_text")).toMatchObject([
    { post: POST, base: "", text: "A pig" },
    { post: copy, base: "A pig", text: "A cow." },
  ]);
});

test("a draft that starts as a copy has everything of the post, with ids of its own", async () => {
  const image = newId();
  await finishPull(db, { since: 0 }, { rows: [wireMedia(image, 1)], seq: 1 });
  const post = {
    segments: [...text("a", image), ...ownText("b")],
    channels: [X, LINKEDIN],
    variants: {
      [X]: { segments: ownText("c", image), settings: { topic: "Mud" }, reminder: null },
      [LINKEDIN]: { segments: null, settings: {}, reminder: true },
    },
    origin: "Claude",
  };
  const id = await startDraft(db, post);
  const copy = view(await getRow(db, "post", id));
  expect(copy).toMatchObject({
    segments: [
      { text: "a", media_ids: [image] },
      { text: "b", media_ids: [] },
    ],
    channels: post.channels,
    variants: { ...post.variants, [X]: { segments: [{ text: "c", media_ids: [image] }] } },
    origin: "Claude",
    copies: [],
  });
  const ids = [...(copy?.segments ?? []), ...(copy?.variants[X]?.segments ?? [])].map(
    ({ id }) => id,
  );
  expect(new Set([...ids, SEGMENT, OWN]).size).toBe(5);
  // The server gets all of it too.
  expect(await takeBatch(db, 100)).toMatchObject([
    { type: "save_post", post: id, base: [], origin: "Claude" },
    { type: "save_channels", add: post.channels },
    { type: "save_variant", channel: X, base: null },
    { type: "save_settings", channel: X, settings: { topic: "Mud" } },
    { type: "save_settings", channel: LINKEDIN, reminder: true },
  ]);
});

test.each(["post", "copy"])(
  "a copy made before the upload has a file of its own, and the %s can be deleted",
  async (deleted) => {
    const media = await storeFile();
    const segments = text("a", media);
    await savePost(db, POST, [], segments);
    await saveAltText(db, media, POST, "", "A pig");
    const copy = await startDraft(db, { ...NO_CHANNELS, segments });
    const own = view(await getRow(db, "post", copy))?.segments ?? [];
    const [file = ""] = own.flatMap(({ media_ids }) => media_ids);
    expect(file).not.toBe(media);

    const [gone, kept] = deleted === "post" ? [POST, copy] : [copy, POST];
    const [goneFile, keptFile] = deleted === "post" ? [media, file] : [file, media];
    await deletePost(db, gone, { segments: gone === POST ? segments : own, copies: [] });
    await sendAll();
    expect(await nextUpload(db)).toMatchObject({
      id: keptFile,
      blob: { size: 5 },
      describe: false,
    });
    expect(await nextUpload(db, new Set([keptFile]))).toBeUndefined();
    expect(await db.blobs.get(goneFile)).toBeUndefined();
    await finishUpload(db, wireMedia(keptFile, 3));
    // Nothing brings the deleted one back.
    expect(await sendAll()).toMatchObject([
      { type: "save_alt_text", post: kept, media: keptFile, text: "A pig" },
      { type: "save_post", post: kept, segments: [{ text: "a", media_ids: [keptFile] }] },
    ]);
    expect(await db.outbox.count()).toBe(0);
  },
);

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

test("a post that was not sent yet gets another time without the server", async () => {
  await savePost(db, POST, [], text("a"));
  await publishNow([X, LINKEDIN], text("a"), 1_000);
  const request = await lastRequest();
  const asked = [X, LINKEDIN].map((channel) => ({ channel, request }));
  await reschedule(db, POST, asked, 2_000);
  expect((await changes()).slice(1)).toMatchObject([
    { type: "publish", at: 2_000, deliveries: [{ channel: X }, { channel: LINKEDIN }] },
  ]);
  // A page that is open takes over the time of another request, and not of the same one.
  const moved = await lastRequest();
  expect(moved).not.toBe(request);
  expect(await unschedule(db, POST, [{ channel: X, request: moved }])).toEqual([]);
  expect((await changes()).slice(1)).toMatchObject([
    { type: "publish", at: 2_000, deliveries: [{ channel: LINKEDIN }] },
  ]);
});

test("the server only hears of the last time that the user chose", async () => {
  const first = { channel: X, request: newId() };
  const lastChange = async () => (await changes()).at(-1)?.id ?? "";
  await reschedule(db, POST, [first], 1_000);
  await reschedule(db, POST, [{ channel: X, request: await lastChange() }], 2_000);
  expect(await changes()).toMatchObject([{ type: "reschedule", at: 2_000, deliveries: [first] }]);

  // It may have that one already.
  await takeBatch(db, 100);
  const sent = { channel: X, request: await lastChange() };
  await reschedule(db, POST, [sent], 3_000);
  expect(await changes()).toMatchObject([
    { type: "reschedule", at: 2_000, deliveries: [first] },
    { type: "reschedule", at: 3_000, deliveries: [{ ...sent, earlier: [first.request] }] },
  ]);

  // And it may have refused both.
  await takeBatch(db, 100);
  const last = { channel: X, request: await lastChange() };
  await reschedule(db, POST, [last], 4_000);
  expect((await changes()).at(-1)).toMatchObject({
    deliveries: [{ ...last, earlier: [sent.request, first.request] }],
  });
});

test("a post that the server has for some channels gets another time there as a whole", async () => {
  await savePost(db, POST, [], text("a"));
  await publishNow([LINKEDIN], text("a"), 1_000);
  const known = { channel: X, request: newId() };
  const unsent = { channel: LINKEDIN, request: await lastRequest() };
  await reschedule(db, POST, [known, unsent], 2_000);
  const [, , moved] = await changes();
  expect((await changes()).slice(1)).toMatchObject([
    { type: "publish", id: unsent.request, at: 1_000 },
    { type: "reschedule", at: 2_000, deliveries: [known, unsent] },
  ]);

  // The server knows none of these requests after a backup was restored.
  await finishPull(db, { since: 0, seen: 5 }, { rows: [], seq: 0 });
  expect((await changes()).slice(-2)).toMatchObject([
    { type: "publish", id: unsent.request },
    { type: "reschedule", deliveries: [known, unsent] },
  ]);

  const asked = [known, unsent].map(({ channel }) => ({ channel, request: moved?.id ?? "" }));
  expect(await unschedule(db, POST, asked)).toEqual([known]);
  expect((await changes()).slice(1)).toMatchObject([{ type: "unschedule", deliveries: [known] }]);
});

test("there is one new time however often it changes, also if accounts come in between", async () => {
  const third = newId();
  const known = { channel: X, request: newId() };
  const at = 1_000;
  let asked = [known];
  const published: Asked[] = [];
  const move = async (at: number) => {
    await reschedule(db, POST, asked, at);
    const request = (await changes()).at(-1)?.id ?? "";
    asked = asked.map((one) => ({ ...one, request }));
  };
  await move(2_000);
  for (const channel of [LINKEDIN, third]) {
    await publishNow([channel], text("a"), at);
    const unsent = { channel, request: await lastRequest() };
    published.push(unsent);
    asked.push(unsent);
    await move(3_000 + published.length);
  }
  // The server can refuse one of the requests, or get them after the first new time.
  expect(await changes()).toMatchObject([
    ...published.map(({ request }) => ({ type: "publish", id: request, at })),
    { type: "reschedule", at: 3_002, deliveries: [known, ...published] },
  ]);
  expect(await unschedule(db, POST, asked)).toEqual([known]);
  expect(await changes()).toMatchObject([{ type: "unschedule", deliveries: [known] }]);
});

test("a new time is no longer about an account where the post is out", async () => {
  const [out, waits] = [X, LINKEDIN].map((channel) => ({ channel, request: newId() })) as [
    Asked,
    Asked,
  ];
  await reschedule(db, POST, [out, waits], 1_000);
  const [change] = await changes();
  await reschedule(db, POST, [{ ...waits, request: change?.id ?? "" }], 2_000);
  expect(await changes()).toMatchObject([{ type: "reschedule", at: 2_000, deliveries: [waits] }]);
});

test("taking a post back is about the request that the server knows", async () => {
  const known = { channel: X, request: newId(), state: "pending" };
  const other = { channel: LINKEDIN, request: known.request };
  await reschedule(db, POST, [known, other], 1_000);
  const [change] = await changes();
  const moved = { ...known, request: change?.id ?? "" };
  await resolveDelivery(db, POST, { ...other, request: moved.request }, true);
  expect(await unschedule(db, POST, [moved])).toEqual([known]);
  // First, because the server moves only the whole post, and the new time can have passed.
  expect(await changes()).toMatchObject([
    { type: "unschedule", deliveries: [{ channel: X, request: known.request }] },
    { type: "reschedule", deliveries: [other] },
    { type: "resolve_delivery", channel: LINKEDIN, earlier: [known.request] },
  ]);
  await db.outbox.clear();

  // The server may know the new one, or refuse it.
  await reschedule(db, POST, [known], 1_000);
  const [sent] = await takeBatch(db, 100);
  const asked = { ...known, request: sent?.id ?? "" };
  expect(await unschedule(db, POST, [asked])).toEqual([asked]);
  expect(await changes()).toMatchObject([
    { type: "reschedule" },
    {
      type: "unschedule",
      deliveries: [{ channel: X, request: sent?.id, earlier: [known.request] }],
    },
  ]);
});

test("an alt text still comes after the post with its file if another change goes first", async () => {
  const [known, other] = [X, LINKEDIN].map((channel) => ({ channel, request: POST })) as [
    Asked,
    Asked,
  ];
  await reschedule(db, POST, [known, other], 1_000);
  const [change] = await changes();
  const file = await storeFile();
  await savePost(db, POST, [], text("Fresh bread", file));
  await saveAltText(db, file, POST, "", "A loaf");
  await unschedule(db, POST, [{ ...known, request: change?.id ?? "" }]);
  const types = ["unschedule", "reschedule", "upload", "save_post", "save_alt_text"];
  expect(typesOf(await changes())).toEqual(types);
});

test("a request takes the place of what failed, and not of what is live", async () => {
  const [failed, live, canceled, first, second] = Array.from({ length: 5 }, () => newId());
  const states = [
    [failed, "failed"],
    [live, "scheduled"],
    [canceled, "canceled"],
  ] as const;
  const deliveries = states.map(([channel, state]) => deliveryLike({ post: POST, channel, state }));
  await publishNow([second, canceled, live, first, failed] as string[], text("a"));
  const shown = progressOf(deliveries, await db.outbox.toArray());
  expect(shown.map(({ channel, state }) => [channel, state])).toEqual([
    [failed, "waiting"],
    [live, "scheduled"],
    [canceled, "waiting"],
    [second, "waiting"],
    [first, "waiting"],
  ]);
});

test("a new time still counts if the server refused the one before it", async () => {
  const delivery = deliveryLike({ post: POST, channel: X, state: "pending", due_at: 1_000 });
  const first = { channel: X, request: delivery.request };
  const shown = async () => progressOf([delivery], await db.outbox.toArray());
  const readNames = async () => {
    const change = (await changes()).at(-1);
    return change?.type === "unschedule" || change?.type === "reschedule" ? change.deliveries : [];
  };
  for (const isSent of [false, true]) {
    await reschedule(db, POST, [first, { channel: LINKEDIN, request: newId() }], 2_000);
    const [refused] = await takeBatch(db, 100);
    const request = refused?.id ?? "";
    await reschedule(db, POST, [{ channel: X, request }], 3_000);
    await finishPush(db, { results: [{ id: request, error: "It is out on LinkedIn." }], rows: [] });
    expect(await shown()).toMatchObject([{ due_at: 3_000, old_due_at: 1_000 }]);

    // Everything after that names what the server has.
    await reschedule(db, POST, await shown(), 4_000);
    expect(await readNames()).toEqual([{ channel: X, request, earlier: [first.request] }]);
    const last = (await changes()).at(-1)?.id ?? "";
    if (isSent) {
      await takeBatch(db, 100);
    }
    await unschedule(db, POST, await shown());
    expect(await readNames()).toEqual([
      isSent
        ? { channel: X, request: last, earlier: [request, first.request] }
        : { channel: X, request, earlier: [first.request] },
    ]);
    expect(await shown()).toMatchObject([{ canceling: true }]);
    await db.outbox.clear();
  }
});

test("a tab that does not show the last time yet does not replace it", async () => {
  const known = { channel: X, request: newId() };
  await reschedule(db, POST, [known], 1_000);
  const old = { channel: X, request: (await changes())[0]?.id ?? "" };
  await reschedule(db, POST, [old], 2_000);
  const [last] = await changes();
  await reschedule(db, POST, [old], 3_000);
  // The server refuses the second one.
  expect(await changes()).toEqual([
    last,
    expect.objectContaining({ type: "reschedule", at: 3_000, deliveries: [old] }),
  ]);
  expect(last).toMatchObject({ at: 2_000, deliveries: [known] });
});

test("a new time of another tab does not lose what it names", async () => {
  await savePost(db, POST, [], text("a"));
  await publishNow([LINKEDIN], text("a"), 1_000);
  const known = { channel: X, request: newId() };
  const unsent = { channel: LINKEDIN, request: await lastRequest() };
  await reschedule(db, POST, [known, unsent], 2_000);
  const before = await changes();
  // This one does not show that yet, and the post is out on X.
  await reschedule(db, POST, [unsent], 3_000);
  expect(await changes()).toEqual([
    ...before,
    expect.objectContaining({ type: "reschedule", at: 3_000, deliveries: [unsent] }),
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

test("an answer of the user says when it was given, and where the post is if they know it", async () => {
  const asked = { channel: X, request: newId() };
  await savePost(db, POST, [], text("a"));
  const before = Date.now();
  await resolveDelivery(db, POST, asked, true, "https://example.com/1");
  await resolveDelivery(db, POST, asked, true, "");
  const [, first, second] = await changes();
  expect(first).toMatchObject({ ...asked, url: "https://example.com/1" });
  expect(first).toHaveProperty("requested_at", expect.any(Number));
  expect((first as ResolveDelivery).requested_at).toBeGreaterThanOrEqual(before);
  expect(second).not.toHaveProperty("url");
  expect(second).not.toHaveProperty("earlier");

  // The server may refuse a new time, and then it knows the post by the request before that.
  await reschedule(db, POST, [asked], 1_000);
  const request = (await changes()).at(-1)?.id ?? "";
  await resolveDelivery(db, POST, { channel: X, request }, true);
  expect((await changes()).at(-1)).toMatchObject({ request, earlier: [asked.request] });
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
  // The server sent no row, so this browser had forgotten the post. To get it back is an edit, maybe a second later.
  expect(await shown()).toEqual({ ...before, edited_at: expect.any(Number) });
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

test("the posts that a text was split into become one again, with what was written since", async () => {
  const [image, later] = [await storeFile(), await storeFile()];
  const part = (text: string, space = "", ...media_ids: string[]) => {
    return { id: newId(), text, media_ids, space };
  };
  const [one, two, three] = [part("One.", "\n\n", image), part("Two.", " "), part("Three.", "\n")];
  const stored = ({ id, text, media_ids }: Segment): Segment => ({ id, text, media_ids });
  const rest = { id: newId(), text: "The rest", media_ids: [] };
  const joinFrom = async (...now: Segment[]) => {
    await savePost(db, POST, (await shown())?.segments ?? [], [...now.map(stored), rest]);
    await joinSegments(db, POST, [one, two, three]);
    const segments = (await shown())?.segments ?? [];
    expect(segments.at(-1)).toEqual(rest);
    return segments.slice(0, -1);
  };
  const joined = { id: one.id, text: "One.\n\nTwo. Three.\n", media_ids: [image] };
  expect(await joinFrom(one, two, three)).toEqual([joined]);

  const edited = { ...two, text: "Two, and more.", media_ids: [later] };
  expect(await joinFrom(one, edited, three)).toEqual([
    { ...joined, text: "One.\n\nTwo, and more. Three.\n", media_ids: [image, later] },
  ]);
  // Another device moved one, or removed some of them. Their words do not come back.
  expect(await joinFrom(three, one, two)).toEqual([joined]);
  expect(await joinFrom(one, three)).toEqual([{ ...joined, text: "One.\n\nThree.\n" }]);
  expect(await joinFrom(two, three)).toEqual([
    { id: two.id, text: "Two. Three.\n", media_ids: [] },
  ]);
  expect(await joinFrom(one)).toEqual([stored(one)]);
  expect(await joinFrom()).toEqual([]);
});

test("a text that was split for one channel becomes one again there", async () => {
  const [first, second] = [...ownText("one"), { id: newId(), text: "two", media_ids: [] }];
  const pieces = [first, second].map((piece) => ({ ...(piece as Segment), space: " " }));
  await savePost(db, POST, [], text("a"));
  await saveVariant(db, POST, X, null, [first, second] as Segment[]);
  await joinSegments(db, POST, pieces, X);
  const variants = { [X]: { segments: ownText("one two ") } };
  expect(await shown()).toMatchObject({ segments: text("a"), variants });
  // The channel got the shared text back, and then another one, whose first post has the same id again.
  for (const segments of [null, ownText("new")]) {
    await saveVariant(db, POST, X, ownText("one two "), segments);
    await joinSegments(db, POST, pieces, X);
    expect(await shown()).toMatchObject({ segments: text("a"), variants: { [X]: { segments } } });
  }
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

test("a schedule that a server may have refused does not go on by itself after a backup was restored", async () => {
  const data = channelLike({ service: "direct" });
  const rows: WireRow[] = [{ entity: "channel", id: X, seq: 1, data }];
  await finishPull(db, { since: 0 }, { rows, seq: 1 });
  await savePost(db, POST, [], text("a"));
  const at = Math.floor(Date.now() / 1000) + 3600;
  await publishNow([X], text("a"), at);
  await takeBatch(db, 100);
  await finishPull(db, { since: 1, seen: 5 }, { rows: [], seq: 0 });
  const last = (await changes()).at(-1);
  expect(last).toMatchObject({ delivery: { channel: X, state: "unknown", due_at: at } });
  expect(last).not.toHaveProperty("delivery.key");
});

test("a new time is the same change after a backup was restored", async () => {
  const delivery = deliveryLike({ post: POST, channel: X, state: "pending", due_at: 1_000 });
  const rows: WireRow[] = [{ entity: "delivery", id: newId(), seq: 1, data: delivery }];
  await finishPull(db, { since: 0 }, { rows, seq: 1 });
  await reschedule(db, POST, [delivery], 2_000);
  const [sent] = await takeBatch(db, 100);
  await reschedule(db, POST, [{ channel: X, request: sent?.id ?? "" }], 3_000);
  await finishPull(db, { since: 1, seen: 5 }, { rows: [], seq: 0 });
  // The server may have published it at that time, and the second one names the first one.
  const [restored, first, second] = await takeBatch(db, 100);
  expect(restored).toMatchObject({ type: "restore_delivery", delivery: { due_at: 1_000 } });
  expect(first).toEqual({ ...sent, resent: true });
  expect(second).toMatchObject({ at: 3_000, deliveries: [{ channel: X, request: sent?.id }] });
  expect(second).not.toHaveProperty("resent");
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
