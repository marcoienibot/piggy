import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { now } from "../src/publish/time";
import { type Delivery, getRow, type Post, view } from "../src/sync/db";
import { newId } from "../src/sync/ids";
import { addChannel, saveAltText, startDraft } from "../src/sync/mutations";
import { claude, says } from "./fakes/claude";
import type { Failure } from "./fakes/postiz";
import { type Device, expectSoon } from "./harness";
import {
  attach,
  channel,
  draft,
  expectStates,
  inAnHour,
  PNG,
  publishAll,
  takeBack,
  World,
} from "./world";

let world: World;

beforeEach(async () => {
  world = await World.start();
});
afterEach(() => world.stop());

test("a post with an image goes out through both services", async () => {
  const phone = await world.connected();
  const [x, mastodon] = [
    await channel(phone, "buffer", "twitter"),
    await channel(phone, "postiz", "mastodon"),
  ];
  const id = await draft(phone, "Hello <world> & all", [[x], [mastodon]]);
  const media = await attach(phone, id);
  await saveAltText(phone.db, media, id, "", "A pig");
  await publishAll(phone, id, null, [x, mastodon]);
  await phone.sent();
  await expectStates(phone, id, "scheduled", "scheduled");

  const [tweet] = world.buffer.published("twitter");
  expect(tweet?.input).toMatchObject({
    text: "Hello <world> & all",
    mode: "shareNow",
    schedulingType: "automatic",
    assets: [{ image: { metadata: { altText: "A pig" } } }],
  });
  expect(world.buffer.assets.get(tweet?.input.assets[0]?.image?.id ?? "")).toEqual(PNG);
  const [toot] = world.postiz.published("mastodon");
  expect(toot?.value).toMatchObject([
    { content: "<p>Hello &lt;world&gt; &amp; all</p>", image: [{ alt: "A pig" }] },
  ]);
  expect(world.postiz.files.get(toot?.value[0]?.image[0]?.path ?? "")).toEqual(PNG);

  await phone.call("POST", "/api/deliveries/check");
  await expectStates(phone, id, "published", "published");
  const urls = (await phone.deliveries(id)).map((delivery) => delivery?.url);
  expect(urls.sort()).toEqual([
    expect.stringContaining("https://mastodon.example/"),
    expect.stringContaining("https://twitter.example/"),
  ]);
});

test("a channel that is chosen before the draft arrives adds nothing to its text", async () => {
  const [phone, laptop] = [await world.device(), await world.device()];
  const { id: channel } = await world.account(phone);
  laptop.goOffline();
  const id = newId();
  await phone.write(id, "Hello");
  await phone.sent();
  // The user opened a link to it. To this browser, it is a new draft.
  await addChannel(laptop.db, id, channel, {});
  laptop.goOnline();
  await laptop.sent();
  for (const device of [phone, laptop]) {
    await expectSoon(async () => expect((await device.post(id))?.channels).toEqual([channel]));
    expect(await device.texts(id)).toEqual(["Hello"]);
  }
});

test("what the AI wrote after the user pressed publish does not go out", async () => {
  await world.server.install("claude", claude(says("A cat.")));
  const [phone, laptop] = [await world.connected(), await world.device()];
  const x = await channel(phone, "buffer", "twitter");
  const id = await draft(phone, "Look", [[x]]);
  const media = await attach(phone, id);
  const image = async ({ db }: Device) => view(await getRow(db, "media", media));
  await expectSoon(async () => expect(await image(phone)).toMatchObject({ alt_source: "pending" }));
  phone.goOffline();
  await publishAll(phone, id, null, [x]);
  await vi.waitFor(
    async () => expect(await image(laptop)).toMatchObject({ alt_text: "A cat." }),
    15_000,
  );

  phone.goOnline();
  await expectStates(phone, id, "scheduled");
  const [sent] = world.buffer.posts;
  expect(sent?.input).toMatchObject({ text: "Look" });
  expect(JSON.stringify(sent?.input)).not.toContain("A cat.");
  // The post shows what went out, everywhere.
  for (const device of [phone, laptop]) {
    await expectSoon(async () => expect(await image(device)).toMatchObject({ alt_text: "" }));
  }
}, 30_000);

test("a post that waits for a file does not go out with an alt text that only its copy showed", async () => {
  const phone = await world.connected();
  const x = await channel(phone, "buffer", "twitter");
  const id = await draft(phone, "Look", [[x]]);
  const media = await attach(phone, id);
  await saveAltText(phone.db, media, id, "", "A pig");
  await phone.sent();
  phone.goOffline();
  await attach(phone, id);
  await publishAll(phone, id, inAnHour(), [x]);
  const copy = await startDraft(phone.db, (await phone.post(id)) as Post);
  await saveAltText(phone.db, media, copy, "A pig", "A cow");
  phone.goOnline();
  await phone.sent();

  // The alt text does not wait for the file. So the user has to look again.
  await expectStates(phone, id, "failed");
  const [delivery] = await phone.deliveries(id);
  expect(delivery?.error).toMatch(/was changed .* Look at it again before you publish it\.$/);
  expect(world.buffer.posts).toEqual([]);
  expect(view(await getRow(phone.db, "media", media))?.alt_text).toBe("A cow");

  await publishAll(phone, id, inAnHour(), [x]);
  await expectStates(phone, id, "scheduled");
  const [first] = world.buffer.posts[0]?.input.assets ?? [];
  expect(first).toMatchObject({ image: { metadata: { altText: "A cow" } } });
});

test("a scheduled post can be taken back, edited and scheduled again", async () => {
  const phone = await world.connected();
  const x = await channel(phone, "buffer", "twitter");
  const discord = await channel(phone, "postiz", "discord");
  const id = await draft(phone, "Later", [[x], [discord, { channel: "discord-news" }]]);
  const at = inAnHour();
  await publishAll(phone, id, at, [x, discord]);
  await expectStates(phone, id, "scheduled", "scheduled");
  expect(world.buffer.posts[0]?.dueAt.getTime()).toBe(at * 1000);
  expect(world.postiz.posts[0]).toMatchObject({
    publishDate: new Date(at * 1000),
    settings: { __type: "discord", channel: "discord-news" },
  });

  // The server has it, so it has to ask the services.
  expect(await takeBack(phone, id, [x, discord])).toHaveLength(2);
  await expectStates(phone, id, "canceled", "canceled");
  expect([world.buffer.posts, world.postiz.posts]).toEqual([[], []]);

  await phone.write(id, "Even later");
  await publishAll(phone, id, at + 60, [x, discord]);
  await expectStates(phone, id, "scheduled", "scheduled");
  expect(world.buffer.posts.map(({ input }) => input.text)).toEqual(["Even later"]);
});

test("a post that is published offline goes out once Piggy can be reached", async () => {
  const phone = await world.connected();
  const x = await channel(phone, "buffer", "twitter");
  phone.goOffline();
  const id = await draft(phone, "From the train", [[x]]);
  await publishAll(phone, id, null, [x]);
  expect(world.buffer.posts).toEqual([]);
  phone.goOnline();
  await expectStates(phone, id, "scheduled");
  expect(world.buffer.posts).toHaveLength(1);
});

test("a post that was taken back offline never gets to the server", async () => {
  const phone = await world.connected();
  const x = await channel(phone, "buffer", "twitter");
  phone.goOffline();
  const id = await draft(phone, "Too early", [[x]]);
  await publishAll(phone, id, null, [x]);
  expect(await takeBack(phone, id, [x])).toEqual([]);
  phone.goOnline();
  await phone.sent();
  expect(await phone.deliveries(id)).toEqual([]);
  expect(world.buffer.posts).toEqual([]);
});

test("nothing is published late without asking", async () => {
  const phone = await world.connected();
  const x = await channel(phone, "buffer", "twitter");
  phone.goOffline();
  const [old, missed] = [await draft(phone, "Now", [[x]]), await draft(phone, "At three", [[x]])];
  await publishAll(phone, old, null, [x]);
  await publishAll(phone, missed, now() - 60, [x]);
  // As if the train had been in the tunnel for 20 minutes.
  await phone.db.outbox.toCollection().modify(({ change }) => {
    if (change.type === "publish" && change.at === null) {
      change.requested_at -= 20 * 60_000;
    }
  });
  phone.goOnline();
  await expectStates(phone, old, "failed");
  await expectStates(phone, missed, "failed");
  expect(world.buffer.posts).toEqual([]);

  // Now the user says that late is fine.
  await publishAll(phone, old, null, [x]);
  await expectStates(phone, old, "scheduled");
  expect(world.buffer.posts).toHaveLength(1);
});

test("two devices that publish the same post publish it once", async () => {
  const phone = await world.connected();
  const laptop = await world.device();
  const x = await channel(phone, "buffer", "twitter");
  const id = await draft(phone, "Only once", [[x]]);
  await phone.sent();
  await expectSoon(async () => expect((await laptop.post(id))?.channels).toEqual([x.id]));
  await Promise.all([publishAll(phone, id, null, [x]), publishAll(laptop, id, null, [x])]);
  await Promise.all([phone.sent(), laptop.sent()]);
  await expectStates(phone, id, "scheduled");
  await expectStates(laptop, id, "scheduled");
  expect(world.buffer.posts).toHaveLength(1);
  // One of them is told why nothing happened.
  const failures = [
    ...(await phone.db.failures.toArray()),
    ...(await laptop.db.failures.toArray()),
  ];
  expect(failures).toMatchObject([{ change: { type: "publish" } }]);
});

test("a post that was edited elsewhere is not published before the user saw it", async () => {
  const phone = await world.connected();
  const laptop = await world.device();
  const x = await channel(phone, "buffer", "twitter");
  const id = await draft(phone, "The price is 10", [[x]]);
  await phone.sent();
  await expectSoon(async () => expect(await laptop.texts(id)).toEqual(["The price is 10"]));
  phone.goOffline();
  await laptop.write(id, "The price is 20");
  await laptop.sent();
  await publishAll(phone, id, null, [x]);
  phone.goOnline();
  await expectStates(phone, id, "failed");
  expect(world.buffer.posts).toEqual([]);
  expect(await phone.texts(id)).toEqual(["The price is 20"]);

  await publishAll(phone, id, null, [x]);
  await expectStates(phone, id, "scheduled");
  expect(world.buffer.posts[0]?.input.text).toBe("The price is 20");
});

test("a lost answer to the browser does not publish twice", async () => {
  const phone = await world.connected();
  const x = await channel(phone, "buffer", "twitter");
  const id = await draft(phone, "Once", [[x]]);
  await phone.sent();
  let lost = 0;
  phone.loseAnswer = (path) => path === "/api/sync/push" && lost++ < 1;
  await publishAll(phone, id, null, [x]);
  await expectSoon(() => expect(lost).toBe(1));
  phone.goOnline();
  await phone.sent();
  await expectStates(phone, id, "scheduled");
  expect(world.buffer.posts).toHaveLength(1);
});

test("what a service refuses can be corrected and published again", async () => {
  const phone = await world.connected();
  const [x, mastodon] = [
    await channel(phone, "buffer", "twitter"),
    await channel(phone, "postiz", "mastodon"),
  ];
  const id = await draft(phone, "Hello", [[x], [mastodon]]);
  world.buffer.trouble = "refuse";
  await publishAll(phone, id, null, [x, mastodon]);
  await expectStates(phone, id, "failed", "scheduled");
  const failed = (await phone.deliveries(id)).find((delivery) => delivery?.state === "failed");
  expect(failed?.error).toContain("This post looks like one that was posted before.");

  await publishAll(phone, id, null, [x]);
  await expectStates(phone, id, "scheduled", "scheduled");
  expect([world.buffer.posts.length, world.postiz.posts.length]).toEqual([1, 1]);
});

test("what Postiz calls an error is not always one", async () => {
  const phone = await world.connected();
  const mastodon = await channel(phone, "postiz", "mastodon");
  const releaseURL = "https://mastodon.example/1";
  const unconfirmed =
    "Your post was sent to Mastodon, but we couldn't confirm it was published. Please check your Acme account before posting again to avoid duplicates.";
  const cases: [Failure, Delivery["state"], RegExp][] = [
    [{ error: null, releaseURL }, "published", /./],
    [{ error: null }, "unknown", /./],
    [{ error: unconfirmed }, "unknown", /./],
    [{ error: "The text is a duplicate." }, "failed", /The text is a duplicate\./],
  ];
  for (const [index, [failure, state, error]] of cases.entries()) {
    const id = await draft(phone, `Post ${index}`, [[mastodon]]);
    await publishAll(phone, id, null, [mastodon]);
    await expectStates(phone, id, "scheduled");
    const post = world.postiz.posts.at(-1);
    if (post) {
      post.failure = failure;
    }
    await phone.call("POST", "/api/deliveries/check");
    await expectStates(phone, id, state);
    const [delivery] = await phone.deliveries(id);
    expect(delivery?.error).toMatch(error);
    expect(delivery?.url).toBe(failure.releaseURL ?? null);
  }
});

test("too many requests: nothing is sent, and the user knows when to try again", async () => {
  const phone = await world.connected();
  const x = await channel(phone, "buffer", "twitter");
  const id = await draft(phone, "Hello", [[x]]);
  world.buffer.trouble = "limit";
  await publishAll(phone, id, null, [x]);
  await expectStates(phone, id, "failed");
  const [failed] = await phone.deliveries(id);
  expect(failed?.retry_at).toBeGreaterThan(now() + 500);
  expect(world.buffer.posts).toEqual([]);
});

test("a restored backup does not make Piggy publish something twice", async () => {
  const phone = await world.connected();
  const [x, mastodon] = [
    await channel(phone, "buffer", "twitter"),
    await channel(phone, "postiz", "mastodon"),
  ];
  const id = await draft(phone, "Before", [[x], [mastodon]]);
  await phone.sent();
  world.server.backUp();
  await publishAll(phone, id, null, [x]);
  await publishAll(phone, id, inAnHour(), [mastodon]);
  await expectStates(phone, id, "scheduled", "scheduled");
  await phone.call("POST", "/api/deliveries/check");
  await expectStates(phone, id, "published", "scheduled");

  phone.goOffline();
  await world.server.restoreBackup();
  phone.cookie = await world.server.signIn();
  // Nobody can find it by its text now, but the phone knows which one it is.
  const [scheduled] = world.postiz.posts;
  scheduled?.value.splice(0, 1, { content: "Changed in Postiz", image: [] });
  phone.goOnline();
  await phone.sent();
  await expectStates(phone, id, "published", "scheduled");
  await publishAll(phone, id, null, [x, mastodon]);
  await phone.sent();
  expect([world.buffer.posts.length, world.postiz.posts.length]).toEqual([1, 1]);
  expect(await phone.db.failures.toArray()).toMatchObject([{ change: { type: "publish" } }]);
  await takeBack(phone, id, [mastodon]);
  await expectStates(phone, id, "canceled", "published");
  expect(world.postiz.posts).toEqual([]);
});

test("Buffer is asked as little as possible", async () => {
  const phone = await world.connected();
  expect(world.buffer.operations).toEqual(["Account", "Channels"]);
  const [x, bluesky] = [
    await channel(phone, "buffer", "twitter"),
    await channel(phone, "buffer", "bluesky"),
  ];
  world.buffer.operations = [];
  const id = await draft(phone, "Two at once", [[x], [bluesky]]);
  await publishAll(phone, id, null, [x, bluesky]);
  await expectStates(phone, id, "scheduled", "scheduled");
  await phone.call("POST", "/api/deliveries/check");
  await expectStates(phone, id, "published", "published");
  expect(world.buffer.operations).toEqual(["CreatePost", "CreatePost", "Statuses"]);
});
