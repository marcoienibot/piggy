import { Dexie } from "dexie";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { loadGroups } from "../src/groups/groups";
import { Db, getRow, NO_CHANNELS, POSTING_TIMES, view, wipe } from "../src/sync/db";
import { newId } from "../src/sync/ids";
import {
  joinSegments,
  saveAltText,
  saveGroup,
  savePost,
  savePostingTimes,
  startDraft,
} from "../src/sync/mutations";
import { mediaOf, without } from "../src/sync/segments";
import { runInOneTab } from "../src/sync/tabs";
import { Device, expectSoon, TestServer } from "./harness";

let server: TestServer;
const devices: Device[] = [];

beforeEach(async () => {
  server = await TestServer.start();
});

afterEach(async () => {
  for (const device of devices.splice(0)) {
    device.stop();
    await device.db.delete();
  }
  await server.stop();
});

async function device() {
  const device = await Device.signedIn(server);
  devices.push(device);
  return device;
}

/** Two devices that both have a post with this text. */
async function twoDevicesWith(text: string) {
  const [phone, laptop] = [await device(), await device()];
  const id = newId();
  await phone.write(id, text);
  await expectSoon(async () => expect(await laptop.texts(id)).toEqual([text]));
  await phone.sent();
  return { phone, laptop, id };
}

const PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
  "base64",
);

/** Adds a file to the only segment of a post, like the composer does. */
async function attach({ db }: Device, id: string, file: File) {
  const media = newId();
  const row = view(await getRow(db, "post", id));
  const from = row?.segments ?? [{ id: newId(), text: "", media_ids: [] }];
  const to = from.map((segment) => ({ ...segment, media_ids: [media] }));
  await db.blobs.put({ id: media, blob: file, name: file.name });
  await savePost(db, id, from, to);
  return media;
}

test("a change appears on the other device", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Hello");
  await laptop.write(id, "Hello world");
  await expectSoon(async () => expect(await phone.texts(id)).toEqual(["Hello world"]));
});

test("two devices change different words offline: both changes are kept", async () => {
  const { phone, laptop, id } = await twoDevicesWith("The quick fox likes the dog");
  phone.goOffline();
  laptop.goOffline();
  await phone.write(id, "The slow fox likes the dog");
  await laptop.write(id, "The quick fox likes the cat");
  phone.goOnline();
  await phone.sent();
  laptop.goOnline();

  for (const device of [phone, laptop]) {
    await expectSoon(async () =>
      expect(await device.texts(id)).toEqual(["The slow fox likes the cat"]),
    );
    expect((await device.post(id))?.copies).toEqual([]);
  }
});

test("two devices change the same word offline: the losing text is kept as a copy", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Meet me on Monday");
  phone.goOffline();
  laptop.goOffline();
  await phone.write(id, "Meet me on Tuesday");
  await laptop.write(id, "Meet me on Friday");
  phone.goOnline();
  await phone.sent();
  laptop.goOnline();

  for (const device of [phone, laptop]) {
    await expectSoon(async () => {
      const post = await device.post(id);
      expect(post?.segments[0]?.text).toBe("Meet me on Tuesday");
      expect(post?.copies).toMatchObject([
        { of: post?.segments[0]?.id, text: "Meet me on Friday" },
      ]);
    });
  }

  // Taking the copy back works like any other change.
  const post = await phone.post(id);
  const [copy] = post?.copies ?? [];
  const segments = post?.segments ?? [];
  await savePost(
    phone.db,
    id,
    segments,
    segments.map((segment) => ({ ...segment, text: copy?.text ?? "" })),
    [copy?.id ?? ""],
  );
  await expectSoon(async () => {
    expect(await laptop.texts(id)).toEqual(["Meet me on Friday"]);
    expect((await laptop.post(id))?.copies).toEqual([]);
  });
});

/** Splits the only post while the device is offline, like the composer does. Returns what an undo needs. */
async function splitOffline(device: Device, id: string, ...texts: string[]) {
  device.goOffline();
  await device.write(id, ...texts);
  return ((await device.post(id))?.segments ?? []).map((piece) => ({ ...piece, space: " " }));
}

test("a text is split while the other device writes: no words are lost, also after an undo", async () => {
  const { phone, laptop, id } = await twoDevicesWith("One pig. Two pigs. Three pigs.");
  const pieces = await splitOffline(phone, id, "One pig.", "Two pigs.", "Three pigs.");
  laptop.goOffline();
  await laptop.write(id, "One big pig. Two pigs. Three pigs.");
  for (const device of [phone, laptop]) {
    device.goOnline();
    await device.sent();
  }
  const split = ["One big pig.", "Two pigs.", "Three pigs."];
  for (const device of [phone, laptop]) {
    await expectSoon(async () => expect(await device.texts(id)).toEqual(split));
  }

  await joinSegments(phone.db, id, pieces);
  await expectSoon(async () => expect(await laptop.texts(id)).toEqual([`${split.join(" ")} `]));
});

test("two devices split the same text offline: parts can be there twice, but no word is lost", async () => {
  const { phone, laptop, id } = await twoDevicesWith("One pig. Two pigs. Three pigs.");
  await splitOffline(phone, id, "One pig.", "Two pigs.", "Three pigs.");
  await splitOffline(laptop, id, "One pig. Two pigs.", "Three pigs.");
  for (const device of [phone, laptop]) {
    device.goOnline();
    await device.sent();
  }
  for (const device of [phone, laptop]) {
    await expectSoon(async () =>
      expect(await device.texts(id)).toEqual([
        "One pig.",
        "Three pigs.",
        "Two pigs.",
        "Three pigs.",
      ]),
    );
  }
});

test("an edit survives that the other device deleted the draft", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Hello");
  laptop.goOffline();
  await laptop.write(id, "Hello world");
  await phone.delete(id);
  await expectSoon(async () => expect((await phone.post(id))?.deleted_at).not.toBeNull());
  await phone.sent();
  laptop.goOnline();

  await expectSoon(async () => {
    expect(await phone.texts(id)).toEqual(["Hello world"]);
    expect((await phone.post(id))?.deleted_at).toBeNull();
  });
});

test("a draft with words the user never saw is not deleted, and the user is told", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Hello");
  laptop.goOffline();
  await phone.write(id, "Hello world");
  await phone.sent();
  await laptop.delete(id);
  const other = newId();
  await laptop.write(other, "Written after the deletion");
  laptop.goOnline();

  await laptop.sent();
  expect(await laptop.post(id)).toMatchObject({ deleted_at: null });
  expect(await laptop.texts(id)).toEqual(["Hello world"]);
  const failures = await laptop.db.failures.toArray();
  expect(failures).toMatchObject([{ change: { type: "delete_post", post: id } }]);
  expect(failures[0]?.error).toMatch(/\w/);
  // The refused change did not stop the next one.
  await expectSoon(async () =>
    expect(await phone.texts(other)).toEqual(["Written after the deletion"]),
  );
});

test("a deletion does not hide a text that lost and that the user never saw", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Good day");
  phone.goOffline();
  await phone.write(id, "Good night");
  await laptop.write(id, "Good evening");
  await laptop.sent();
  laptop.goOffline();
  phone.goOnline();
  await phone.sent();
  await laptop.delete(id);
  laptop.goOnline();
  await laptop.sent();

  expect(await laptop.post(id)).toMatchObject({
    copies: [{ text: "Good night" }],
    deleted_at: null,
  });
  expect(await laptop.db.failures.count()).toBe(1);
});

test("an image with an alt text that the user never saw is not removed", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Look");
  const media = await attach(phone, id, new File([PNG], "pig.png", { type: "image/png" }));
  await phone.sent();
  await expectSoon(async () =>
    expect((await laptop.post(id))?.segments[0]?.media_ids).toEqual([media]),
  );
  laptop.goOffline();
  await saveAltText(phone.db, media, id, "", "A pig");
  await phone.sent();
  const segments = (await laptop.post(id))?.segments ?? [];
  await savePost(
    laptop.db,
    id,
    segments,
    segments.map((segment) => ({ ...segment, media_ids: [] })),
  );
  laptop.goOnline();
  await expectSoon(async () => {
    expect((await laptop.post(id))?.segments[0]?.media_ids).toEqual([media]);
    expect(view(await getRow(laptop.db, "media", media))?.alt_text).toBe("A pig");
  });

  laptop.goOffline();
  await saveAltText(phone.db, media, id, "A pig", "A boar");
  await phone.sent();
  await laptop.delete(id);
  laptop.goOnline();
  await laptop.sent();
  expect(await laptop.post(id)).toMatchObject({ deleted_at: null });
  expect(await laptop.db.failures.count()).toBe(1);

  await expectSoon(async () =>
    expect(view(await getRow(laptop.db, "media", media))?.alt_text).toBe("A boar"),
  );
  await laptop.delete(id);
  await laptop.sent();
  expect((await laptop.post(id))?.deleted_at).toBeTruthy();
});

test("a copy that the user takes back is not lost if it loses again", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Look");
  const media = await attach(phone, id, new File([PNG], "pig.png", { type: "image/png" }));
  await phone.sent();
  await saveAltText(phone.db, media, id, "", "Cow");
  await phone.sent();
  await saveAltText(laptop.db, media, id, "", "Boar");
  await laptop.sent();
  await expectSoon(async () =>
    expect((await laptop.post(id))?.copies).toMatchObject([{ of: media, text: "Boar" }]),
  );
  laptop.goOffline();
  await saveAltText(phone.db, media, id, "Cow", "Sheep");
  await phone.sent();
  const { segments = [], copies = [] } = (await laptop.post(id)) ?? {};
  await saveAltText(laptop.db, media, id, "Cow", "Boar");
  await savePost(laptop.db, id, segments, segments, [copies[0]?.id ?? ""]);
  laptop.goOnline();
  await laptop.sent();

  expect(view(await getRow(laptop.db, "media", media))?.alt_text).toBe("Sheep");
  expect((await laptop.post(id))?.copies).toMatchObject([{ of: media, text: "Boar" }]);
});

test("a server that lost its data gets the drafts back from a browser", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Hello");
  const media = await attach(phone, id, new File([PNG], "pig.png", { type: "image/png" }));
  await saveAltText(phone.db, media, id, "", "A pig");
  await phone.sent();
  await expectSoon(async () => {
    const image = view(await getRow(laptop.db, "media", media));
    expect(image?.alt_text).toBe("A pig");
  });
  laptop.goOffline();
  await server.kill();
  server.sql(
    "DELETE FROM post; DELETE FROM media; DELETE FROM change; DELETE FROM sqlite_sequence",
  );
  await server.run();
  phone.goOnline();

  const tablet = await device();
  await expectSoon(async () => {
    expect((await tablet.post(id))?.segments).toMatchObject([
      { text: "Hello", media_ids: [media] },
    ]);
    expect(view(await getRow(tablet.db, "media", media))?.alt_text).toBe("A pig");
  });
  expect((await tablet.post(id))?.copies).toEqual([]);
  expect(await phone.db.failures.count()).toBe(0);
});

const postingTimes = async ({ db }: Device) =>
  view(await getRow(db, "posting_times", POSTING_TIMES))?.times;

test("two devices change the posting times offline, and both changes count", async () => {
  const [phone, laptop] = [await device(), await device()];
  await savePostingTimes(phone.db, { add: { "09:00": [1, 2, 3] } });
  await expectSoon(async () => expect(await postingTimes(laptop)).toEqual({ "09:00": [1, 2, 3] }));
  phone.goOffline();
  laptop.goOffline();
  await savePostingTimes(phone.db, { add: { "18:30": [6] }, remove: { "09:00": [1] } });
  await savePostingTimes(laptop.db, { add: { "09:00": [7] }, remove: { "09:00": [2] } });
  phone.goOnline();
  laptop.goOnline();
  for (const device of [phone, laptop]) {
    await expectSoon(async () =>
      expect(await postingTimes(device)).toEqual({ "09:00": [3, 7], "18:30": [6] }),
    );
  }
});

test("the posting times come back after a backup was restored", async () => {
  const phone = await device();
  await phone.write(newId(), "Before the backup");
  await phone.sent();
  server.backUp();
  await savePostingTimes(phone.db, { add: { "09:00": [1, 2, 3] } });
  await phone.sent();
  await server.restoreBackup();
  phone.goOnline();
  const laptop = await device();
  await expectSoon(async () => expect(await postingTimes(laptop)).toEqual({ "09:00": [1, 2, 3] }));
});

test("two devices change a group offline, and it comes back after a backup was restored", async () => {
  const [phone, laptop] = [await device(), await device()];
  await phone.write(newId(), "Before the backup");
  await phone.sent();
  server.backUp();
  const id = newId();
  const [x = "", mastodon = "", bluesky = ""] = [newId(), newId(), newId()].sort();
  const channels = async (device: Device) =>
    (await loadGroups(device.db)).map(({ name, channels }) => [name, channels.toSorted()]);
  await saveGroup(phone.db, id, { name: "Bakery", add: [x, mastodon], is_new: true });
  await expectSoon(async () => expect(await channels(laptop)).toEqual([["Bakery", [x, mastodon]]]));
  phone.goOffline();
  laptop.goOffline();
  await saveGroup(phone.db, id, { name: "The Bakery", remove: [x] });
  await saveGroup(laptop.db, id, { add: [bluesky] });
  phone.goOnline();
  laptop.goOnline();
  const both = [["The Bakery", [mastodon, bluesky]]];
  for (const device of [phone, laptop]) {
    await expectSoon(async () => expect(await channels(device)).toEqual(both));
  }

  laptop.stop();
  await server.restoreBackup();
  phone.goOnline();
  const tablet = await device();
  await expectSoon(async () => expect(await channels(tablet)).toEqual(both));
});

test("the server refuses posting times that it does not know, and says why", async () => {
  const phone = await device();
  await savePostingTimes(phone.db, { add: { "09:00": [1] } });
  await savePostingTimes(phone.db, { add: { "24:00": [1] } });
  await phone.sent();
  expect(await postingTimes(phone)).toEqual({ "09:00": [1] });
  expect(await phone.db.failures.toArray()).toMatchObject([
    { error: expect.stringContaining("00:00 to 23:59") },
  ]);
});

test("after a backup was restored, no words are lost that were written since", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Monday morning");
  const media = await attach(phone, id, new File([PNG], "pig.png", { type: "image/png" }));
  await saveAltText(phone.db, media, id, "", "A pig");
  await phone.sent();
  const altText = async ({ db }: Device) => view(await getRow(db, "media", media))?.alt_text;
  await expectSoon(async () => expect(await altText(laptop)).toBe("A pig"));
  server.backUp();
  await laptop.write(id, "Tuesday morning");
  await saveAltText(laptop.db, media, id, "A pig", "A cow today");
  const other = newId();
  await laptop.write(other, "Hello dog");
  await laptop.sent();
  await expectSoon(async () => {
    const cursor = (await laptop.db.meta.get("cursor"))?.value;
    expect(cursor).toBe(
      (await laptop.db.rows.toArray()).reduce((n, row) => Math.max(n, row.seq), 0),
    );
  });

  // The laptop never showed the image, so it only has the alt text.
  expect(await laptop.db.blobs.count()).toBe(0);
  phone.stop();
  laptop.goOffline();
  await laptop.write(id, "Tuesday evening");
  await saveAltText(laptop.db, media, id, "A cow today", "A cow tomorrow");
  // Two tabs that did not see the change of the other one.
  const dog = (await laptop.post(other))?.segments ?? [];
  const write = (text: string) => dog.map((segment) => ({ ...segment, text }));
  await savePost(laptop.db, other, dog, write("Hello cat"));
  await savePost(laptop.db, other, dog, write("Goodbye dog"));
  await server.restoreBackup();
  laptop.goOnline();
  await laptop.sent();

  const tablet = await device();
  await expectSoon(async () => {
    expect(await tablet.texts(id)).toEqual(["Monday morning"]);
    const copies = (await tablet.post(id))?.copies.map(({ text }) => text);
    expect(copies).toEqual(["Tuesday evening", "A cow tomorrow"]);
    expect(await altText(tablet)).toBe("A pig");
    expect(await tablet.texts(other)).toEqual(["Goodbye cat"]);
  });
  expect(await laptop.db.failures.count()).toBe(0);
});

test("after a backup was restored, what was done to images is not lost", async () => {
  const { phone, id } = await twoDevicesWith("Look");
  await attach(phone, id, new File([PNG], "pig.png", { type: "image/png" }));
  await phone.sent();
  server.backUp();
  await phone.write(id, "Look at this");
  await phone.sent();
  phone.goOffline();
  const from = (await phone.post(id))?.segments ?? [];
  await savePost(phone.db, id, from, without(from, new Set(mediaOf(from))));
  const other = newId();
  const media = await attach(phone, other, new File([PNG], "cow.png", { type: "image/png" }));
  await saveAltText(phone.db, media, other, "", "A cow");
  await server.restoreBackup();
  phone.goOnline();
  await phone.sent();

  const tablet = await device();
  await expectSoon(async () => {
    expect((await tablet.post(id))?.segments[0]?.media_ids).toEqual([]);
    expect((await tablet.post(other))?.segments[0]?.media_ids).toEqual([media]);
    expect(view(await getRow(tablet.db, "media", media))?.alt_text).toBe("A cow");
  });
  expect(await phone.db.failures.count()).toBe(0);
});

test("a push whose answer was lost is sent again and applied once", async () => {
  const phone = await device();
  const laptop = await device();
  const id = newId();
  let lost = 0;
  phone.loseAnswer = (path) => path === "/api/sync/push" && lost++ === 0;
  await phone.write(id, "one");
  await expectSoon(() => expect(lost).toBe(1));
  expect(await phone.waiting()).toBe(1);
  expect(await phone.texts(id)).toEqual(["one"]);

  // What is written now must not end up in the change that the server already has.
  await phone.write(id, "one two");
  await expectSoon(async () => expect(await laptop.texts(id)).toEqual(["one"]));
  phone.goOnline();
  await phone.sent();

  await expectSoon(async () => expect(await laptop.texts(id)).toEqual(["one two"]));
  expect((await laptop.post(id))?.copies).toEqual([]);
  expect(await phone.db.failures.count()).toBe(0);
});

test("a refusal whose answer was lost still reaches the user", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Hello");
  laptop.goOffline();
  await phone.write(id, "Hello world");
  await phone.sent();
  await laptop.delete(id);
  let lost = 0;
  laptop.loseAnswer = (path) => path === "/api/sync/push" && lost++ === 0;
  laptop.goOnline();
  await expectSoon(() => expect(lost).toBe(1));
  laptop.goOnline();

  await laptop.sent();
  expect(await laptop.db.failures.count()).toBe(1);
});

test("a device that missed all events catches up when it reconnects", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Hello");
  laptop.goOffline();
  await phone.write(id, "Hello world");
  const other = newId();
  await phone.write(other, "New");
  await phone.sent();
  expect(await laptop.texts(id)).toEqual(["Hello"]);

  laptop.goOnline();
  await expectSoon(async () => {
    expect(await laptop.texts(id)).toEqual(["Hello world"]);
    expect(await laptop.texts(other)).toEqual(["New"]);
  });
});

test("a device reconnects by itself after the server restarted", { timeout: 40_000 }, async () => {
  const { phone, laptop, id } = await twoDevicesWith("Hello");
  await server.kill();
  await expectSoon(() => expect(laptop.troubles).toHaveBeenCalled());
  await phone.write(id, "Hello world");
  await server.run();
  // The first new attempt comes after 5 seconds.
  await vi.waitFor(async () => expect(await laptop.texts(id)).toEqual(["Hello world"]), 20_000);
});

test("changes wait while the session has expired, and are sent after signing in", async () => {
  const phone = await device();
  const laptop = await device();
  const id = newId();
  await phone.write(id, "Hello");
  await phone.sent();
  server.sql("UPDATE session SET expires_at = 0");
  await phone.write(id, "Hello world");
  await expectSoon(() => expect(phone.troubles).toHaveBeenCalled());
  phone.stop();
  expect(await phone.waiting()).toBe(1);
  expect(await phone.texts(id)).toEqual(["Hello world"]);
  expect(await phone.db.failures.count()).toBe(0);

  phone.cookie = await server.signIn();
  phone.start();
  await phone.sent();
  laptop.cookie = await server.signIn();
  laptop.goOnline();
  await expectSoon(async () => expect(await laptop.texts(id)).toEqual(["Hello world"]));
});

test("two tabs share the drafts and the work", async () => {
  const [laptop, phone] = [await device(), await device()];
  laptop.stop();
  const stop = new AbortController();
  const page = (visibilityState: DocumentVisibilityState) =>
    Object.assign(new EventTarget(), { visibilityState }) as unknown as Document;
  const second = laptop.openTab();
  const [firstPage, secondPage] = [page("visible"), page("hidden")];
  laptop.engine = undefined;
  runInOneTab((signal) => laptop.run(signal), stop.signal, firstPage);
  await expectSoon(() => expect(laptop.engine).toBeDefined());
  runInOneTab((signal) => second.run(signal), stop.signal, secondPage);

  // The second tab writes, the first one sends.
  const id = newId();
  await second.write(id, "Hello");
  expect(await laptop.texts(id)).toEqual(["Hello"]);
  await expectSoon(async () => expect(await phone.texts(id)).toEqual(["Hello"]));
  expect(second.engine).toBeUndefined();

  // The tab the user looks at takes over, also from a frozen one.
  Object.assign(secondPage, { visibilityState: "visible" });
  secondPage.dispatchEvent(new Event("visibilitychange"));
  await expectSoon(() => expect(second.engine).toBeDefined());
  await laptop.write(id, "Hello world");
  await expectSoon(async () => expect(await phone.texts(id)).toEqual(["Hello world"]));
  expect(second.requests).toContain("POST /api/sync/push");
  stop.abort();
  second.db.close();
});

test("two tabs that send at the same time do no harm", async () => {
  const [laptop, phone] = [await device(), await device()];
  const second = laptop.openTab();
  devices.push(second);
  second.start();
  const id = newId();
  for (const text of ["a", "a b", "a b c", "a b c d"]) {
    await laptop.write(id, text);
    await new Promise((resolve) => setTimeout(resolve, 15));
  }
  await laptop.sent();
  await expectSoon(async () => expect(await phone.texts(id)).toEqual(["a b c d"]));
  expect((await phone.post(id))?.copies).toEqual([]);
  expect(await laptop.db.failures.count()).toBe(0);
});

test("changes that wait survive an update of the app, also in an old tab", async () => {
  const name = newId();
  const replaced = vi.fn();
  const old = new Db(name, replaced);
  const id = newId();
  const segments = [{ id: newId(), text: "Written with the old version", media_ids: [] }];
  await savePost(old, id, [], segments);

  // The next version of the app adds a table.
  const next = new Dexie(name);
  next.version(1).stores({
    rows: "[entity+id]",
    outbox: "++n, &change.id, [entity+row]",
    blobs: "id",
    failures: "id",
    meta: "key",
  });
  next.version(2).stores({ later: "id" });
  await next.open();
  expect(replaced).toHaveBeenCalledOnce();
  await expect(savePost(old, id, segments, segments)).rejects.toThrow();
  next.close();

  const updated = new Device(server, name);
  devices.push(updated);
  updated.cookie = await server.signIn();
  updated.start();
  await updated.sent();
  const laptop = await device();
  await expectSoon(async () =>
    expect(await laptop.texts(id)).toEqual(["Written with the old version"]),
  );
});

test("signing out deletes everything, and other tabs cannot bring it back", async () => {
  const phone = await device();
  await phone.write(newId(), "Secret");
  await phone.sent();
  const replaced = vi.fn();
  const tab = new Db(phone.db.name, replaced);
  expect(await tab.rows.count()).toBe(1);

  phone.stop();
  expect(await wipe(phone.db, [])).toBe(true);
  expect(replaced).toHaveBeenCalledOnce();
  await expect(savePost(tab, newId(), [], [])).rejects.toThrow();
  expect(await phone.db.rows.count()).toBe(0);
  expect(await phone.db.meta.count()).toBe(0);
});

test("an image added offline is uploaded before the post uses it", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Look");
  phone.goOffline();
  phone.requests.length = 0;
  const media = await attach(phone, id, new File([PNG], "pig.png", { type: "image/png" }));
  await saveAltText(phone.db, media, id, "", "A pig");
  phone.goOnline();
  await phone.sent();

  await expectSoon(async () => {
    expect((await laptop.post(id))?.segments[0]?.media_ids).toEqual([media]);
    expect(view(await getRow(laptop.db, "media", media))).toMatchObject({
      mime: "image/png",
      size: PNG.length,
      width: 1,
      height: 1,
      alt_text: "A pig",
    });
  });
  const [first] = phone.requests.filter((request) => !request.startsWith("GET"));
  expect(first).toBe(`PUT /api/media/${media}?describe=false`);
  // The image stays in this browser, so that it can be seen offline.
  expect((await phone.db.blobs.get(media))?.blob.size).toBe(PNG.length);
});

test("a copy made offline keeps its image when the other post is deleted", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Look");
  phone.goOffline();
  const media = await attach(phone, id, new File([PNG], "pig.png", { type: "image/png" }));
  await saveAltText(phone.db, media, id, "", "A pig");
  const post = await phone.post(id);
  const copy = await startDraft(phone.db, post ?? { segments: [], ...NO_CHANNELS });
  await phone.delete(id);
  phone.goOnline();
  await phone.sent();

  await expectSoon(async () => {
    expect((await laptop.post(id))?.deleted_at).not.toBeNull();
    const [image = ""] = mediaOf((await laptop.post(copy))?.segments ?? null);
    expect(view(await getRow(laptop.db, "media", image))?.alt_text).toBe("A pig");
    expect(await laptop.texts(copy)).toEqual(["Look"]);
  });
  // Only that of the copy got to the server.
  expect(phone.requests.filter((request) => request.startsWith("PUT"))).toHaveLength(1);
  expect(await phone.db.failures.count()).toBe(0);
});

test("an upload goes on after the connection was lost, also without events", {
  timeout: 30_000,
}, async () => {
  const { phone, id } = await twoDevicesWith("Look");
  phone.stop();
  await attach(phone, id, new File([PNG], "pig.png", { type: "image/png" }));
  const { fetch } = phone;
  const events = new AbortController();
  let uploads = 0;
  phone.fetch = async (path, init) => {
    if (path === "/api/sync/events") {
      return fetch(path, { ...init, signal: events.signal });
    }
    if (String(path).startsWith("/api/media/") && ++uploads === 1) {
      events.abort();
      throw new TypeError("Failed to fetch");
    }
    return fetch(path, init);
  };
  phone.start();
  // It tries again after 5 seconds. A proxy may never let events through.
  await vi.waitFor(async () => expect(await phone.waiting()).toBe(0), 10_000);
  expect(uploads).toBe(2);
});

test("words do not wait for a file that cannot be uploaded", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Look");
  phone.stop();
  const media = await attach(phone, id, new File([PNG], "pig.png", { type: "image/png" }));
  await phone.write(id, "Look at this");
  const { fetch } = phone;
  phone.fetch = async (path, init) => {
    if (String(path).startsWith("/api/media/")) {
      throw new TypeError("Failed to fetch");
    }
    return fetch(path, init);
  };
  phone.start();

  await expectSoon(async () => expect(await laptop.texts(id)).toEqual(["Look at this"]));
  expect((await laptop.post(id))?.segments[0]?.media_ids).toEqual([]);
  expect((await phone.post(id))?.segments[0]?.media_ids).toEqual([media]);
  expect(await phone.waiting()).toBe(2);
});

test("a refused file does not stop the post, and the user is told", async () => {
  const { phone, laptop, id } = await twoDevicesWith("Look");
  phone.goOffline();
  await attach(phone, id, new File(["not an image"], "pig.png", { type: "image/png" }));
  await phone.write(id, "Look at this");
  phone.goOnline();
  await phone.sent();

  await expectSoon(async () => expect(await laptop.texts(id)).toEqual(["Look at this"]));
  expect((await phone.post(id))?.segments[0]?.media_ids).toEqual([]);
  expect(await phone.db.failures.toArray()).toMatchObject([
    { change: { type: "upload", name: "pig.png" } },
  ]);
  expect(await phone.db.blobs.count()).toBe(0);
});

test("a large upload does not stay in the memory of the server", { timeout: 30_000 }, async () => {
  const phone = await device();
  await phone.write(newId(), "Look");
  await phone.sent();
  const before = server.memory();
  const megabytes = 200;
  const response = await phone.fetch(`/api/media/${newId()}`, {
    method: "PUT",
    body: new Blob([PNG, ...Array(megabytes).fill(new Uint8Array(2 ** 20))]),
  });
  expect(response.status).toBe(200);
  const after = server.memory();
  console.log(`Memory of the server: ${before.toFixed(1)} MB, then ${after.toFixed(1)} MB`);
  expect(after - before).toBeLessThan(megabytes / 10);
});

test("another Piggy with the same data does not start", async () => {
  const { code, output } = await server.startAnother();
  expect(code).toBe(1);
  expect(output).toMatch(/^Error: another Piggy is using the data directory/);
  // The lock is gone with the process, however it ends.
  await server.kill("SIGKILL");
  await server.run();
});
