import { test as base } from "vitest";
import type { Delivery, WireRow } from "../src/sync/db";
import { resolveDelivery, saveSettings } from "../src/sync/mutations";
import type { BufferPost } from "./fakes/buffer";
import { expectSoon } from "./harness";
import { channel, draft, expectStates, inAnHour, publishAll, World } from "./world";

/**
 * These wait for the server, so they run at the same time, each in a world of its own. Each one needs its own `expect`
 * too, because the global one only knows the test that started last.
 */
const test = base.extend<{ world: World }>({
  // biome-ignore lint/correctness/noEmptyPattern: Vitest reads the names of the fixtures from here
  world: async ({}, use) => {
    const world = await World.start();
    await use(world);
    await world.stop();
  },
});

/** The server looks 30 seconds after the request, because a service can be slow to show a post. */
const LOOK_UP_MS = 60_000;

for (const service of ["buffer", "postiz"] as const) {
  test.concurrent(
    `a post that ${service} accepted without an answer is found and not sent again`,
    async ({ world, expect }) => {
      const phone = await world.connected();
      const platform = service === "buffer" ? "twitter" : "mastodon";
      const target = await channel(phone, service, platform);
      world[service].trouble = "drop-after";
      const id = await draft(phone, "Did it arrive?", [[target]]);
      await publishAll(phone, id, inAnHour(), [target]);
      await expectStates(phone, id, "unknown");
      await expect
        .poll(async () => (await phone.deliveries(id))[0]?.state, { timeout: LOOK_UP_MS })
        .toBe("scheduled");
      expect(world[service].posts).toHaveLength(1);
    },
    LOOK_UP_MS + 20_000,
  );
}

test.concurrent(
  "a post that Mastodon published without an answer is found and not sent again",
  async ({ world, expect }) => {
    const phone = await world.device();
    const mastodon = await world.account(phone);
    world.mastodon.trouble = "drop-after";
    const id = await draft(phone, "Did it arrive?", [[mastodon]]);
    await publishAll(phone, id, null, [mastodon]);
    await expectStates(phone, id, "unknown");
    await expect
      .poll(async () => (await phone.deliveries(id))[0]?.state, { timeout: LOOK_UP_MS })
      .toBe("published");
    expect((await phone.deliveries(id))[0]?.url).toBe("https://mastodon.example/@acme/1");
    expect(world.mastodon.count("POST /api/v1/statuses")).toBe(1);
  },
  LOOK_UP_MS + 20_000,
);

for (const network of ["devto", "wordpress"] as const) {
  test.concurrent(
    `an article that ${network} published without an answer is found and not published again`,
    async ({ world, expect }) => {
      const phone = await world.device();
      const isDevto = network === "devto";
      const target = await (isDevto ? world.devtoAccount(phone) : world.site(phone));
      world[network].trouble = "drop-after";
      const settings = { title: "Pigs", ...(isDevto && { ai_disclosure_level: "no_ai" }) };
      const id = await draft(phone, "Did it arrive?", [[target, settings]]);
      await publishAll(phone, id, null, [target]);
      await expectStates(phone, id, "unknown");
      await expect
        .poll(async () => (await phone.deliveries(id))[0]?.state, { timeout: LOOK_UP_MS })
        .toBe("published");
      expect((await phone.deliveries(id))[0]?.url).toMatch(/^https:\/\/.*\/pigs/);
      const known = isDevto ? world.devto.articles : world.wordpress.posts;
      expect(known).toMatchObject([{ title: "Pigs" }]);
      expect(known[0]?.publishedAt).toBeDefined();
    },
    LOOK_UP_MS + 20_000,
  );
}

test.concurrent(
  "a post that Discord published without an answer is found and not sent again",
  async ({ world, expect }) => {
    const { discord } = world;
    const phone = await world.device();
    const news = await world.room(phone);
    discord.trouble = "drop-after";
    const id = await draft(phone, "Did it arrive?", [[news]]);
    await publishAll(phone, id, null, [news]);
    await expectStates(phone, id, "unknown");
    await expect
      .poll(async () => (await phone.deliveries(id))[0]?.state, { timeout: LOOK_UP_MS })
      .toBe("published");
    const url = `https://discord.com/channels/100/200/${discord.messages[0]?.id}`;
    expect((await phone.deliveries(id))[0]?.url).toBe(url);
    expect(discord.count("POST /api/v10/channels/200/messages")).toBe(1);
  },
  LOOK_UP_MS + 20_000,
);

test.concurrent("a post that Telegram published without an answer is left to the user", async ({
  world,
  expect,
}) => {
  const { server, telegram } = world;
  const phone = await world.device();
  const news = await world.chat(phone);
  telegram.trouble = "drop-after";
  const id = await draft(phone, "Did it arrive?", [[news]]);
  await publishAll(phone, id, null, [news]);
  await expectStates(phone, id, "unknown");
  // Another start does not send it again either.
  await server.kill("SIGKILL");
  await server.run();
  phone.goOnline();
  // The phone still shows what it knew before.
  const { rows } = await phone.call("GET", "/api/sync/pull?since=0");
  const unknown = rows.find(({ entity }: WireRow) => entity === "delivery").data as Delivery;
  expect(unknown).toMatchObject({ post: id, state: "unknown", check_at: null });
  expect(unknown.error).toContain("Look on Telegram, and then say here what you found.");

  await resolveDelivery(phone.db, id, unknown, true);
  await expectStates(phone, id, "published");
  expect(telegram.count("/sendMessage")).toBe(1);
});

test.concurrent(
  "a thread on Bluesky is found at once, and published again only if it is not there",
  async ({ world, expect }) => {
    const { bluesky } = world;
    const phone = await world.device();
    const acme = await world.blueskyAccount(phone);
    const texts = () =>
      [...bluesky.records.values()].flatMap(({ text }) => (text === undefined ? [] : [text]));
    const publishThread = async (...thread: [string, ...string[]]) => {
      const id = await draft(phone, thread[0], [[acme]]);
      await phone.write(id, ...thread);
      await publishAll(phone, id, null, [acme]);
      return id;
    };
    bluesky.trouble = "drop-after";
    const found = await publishThread("One", "Two");
    await expectStates(phone, found, "published");
    expect(texts()).toEqual(["One", "Two"]);

    bluesky.trouble = "crash";
    const lost = await publishThread("Three", "Four");
    await expectStates(phone, lost, "unknown");
    await expect
      .poll(async () => (await phone.deliveries(lost))[0]?.state, { timeout: LOOK_UP_MS })
      .toBe("failed");
    expect(texts()).toEqual(["One", "Two"]);
    await publishAll(phone, lost, null, [acme]);
    await expectStates(phone, lost, "published");
    expect(texts()).toEqual(["One", "Two", "Three", "Four"]);
  },
  LOOK_UP_MS + 20_000,
);

for (const [replies, rules] of [
  ["followers", [[{ $type: "app.bsky.feed.threadgate#followerRule" }]]],
  ["everyone", []],
] as const) {
  test.concurrent(
    `a post that was deleted on Bluesky goes out again, and ${replies} can reply`,
    async ({ world, expect }) => {
      const { bluesky, server } = world;
      const phone = await world.device();
      const acme = await world.blueskyAccount(phone);
      const id = await draft(phone, "Closed", [[acme, { replies: "nobody" }]]);
      bluesky.trouble = "hang";
      await publishAll(phone, id, null, [acme]);
      const posts = () => [...bluesky.records.keys()].filter((uri) => uri.includes("feed.post"));
      await expect.poll(posts, { timeout: 5_000 }).toHaveLength(1);
      await server.kill("SIGKILL");
      // The app of Bluesky deletes the post, but not who can reply to it.
      for (const uri of posts()) {
        bluesky.records.delete(uri);
      }
      await server.run();
      phone.goOnline();
      await expect
        .poll(async () => (await phone.deliveries(id))[0]?.state, { timeout: LOOK_UP_MS })
        .toBe("failed");

      await phone.write(id, "Open");
      await saveSettings(phone.db, id, acme.id, { settings: { replies } });
      await publishAll(phone, id, null, [acme]);
      await expectStates(phone, id, "published");
      const records = [...bluesky.records.values()];
      expect(records.flatMap(({ text = [] }) => text)).toEqual(["Open"]);
      expect(records.flatMap(({ allow }) => (allow === undefined ? [] : [allow]))).toEqual(rules);
    },
    LOOK_UP_MS + 20_000,
  );
}

test.concurrent(
  "a post is found no matter how many came after it",
  async ({ world, expect }) => {
    const { buffer } = world;
    const phone = await world.connected();
    const x = await channel(phone, "buffer", "twitter");
    buffer.trouble = "drop-after";
    const id = await draft(phone, "The first of many", [[x]]);
    await publishAll(phone, id, inAnHour(), [x]);
    await expectStates(phone, id, "unknown");
    const [sent] = buffer.posts as [BufferPost];
    // As many as Buffer answers at once.
    for (let n = 1; n <= 100; n++) {
      const createdAt = new Date(sent.createdAt.getTime() + n);
      const input = { ...sent.input, text: `Number ${n}` };
      buffer.posts.push({ ...sent, id: `later-${n}`, input, createdAt });
    }
    await expect
      .poll(async () => (await phone.deliveries(id))[0]?.state, { timeout: LOOK_UP_MS })
      .toBe("scheduled");
  },
  LOOK_UP_MS + 20_000,
);

test.concurrent(
  "a post that did not arrive can be published again",
  async ({ world, expect }) => {
    const phone = await world.connected();
    const x = await channel(phone, "buffer", "twitter");
    world.buffer.trouble = "crash";
    const id = await draft(phone, "Lost", [[x]]);
    await publishAll(phone, id, null, [x]);
    await expectStates(phone, id, "unknown");
    await expect
      .poll(async () => (await phone.deliveries(id))[0]?.state, { timeout: LOOK_UP_MS })
      .toBe("failed");
    await publishAll(phone, id, null, [x]);
    await expectStates(phone, id, "scheduled");
    expect(world.buffer.posts).toHaveLength(1);
  },
  LOOK_UP_MS + 20_000,
);

test.concurrent(
  "a lost answer followed by a restored backup does not publish twice",
  async ({ world, expect }) => {
    const { server, buffer } = world;
    const phone = await world.connected();
    const x = await channel(phone, "buffer", "twitter");
    const id = await draft(phone, "Once", [[x]]);
    await phone.sent();
    server.backUp();
    // The phone never hears of it, so it cannot tell that the server is older afterwards.
    phone.requests.length = 0;
    phone.loseAnswer = () => phone.requests.includes("POST /api/sync/push");
    await publishAll(phone, id, inAnHour(), [x]);
    await expectSoon(() => expect(buffer.posts).toHaveLength(1));
    phone.goOffline();
    await server.restoreBackup();
    phone.cookie = await server.signIn();
    phone.loseAnswer = () => false;
    phone.goOnline();
    await phone.sent();
    await expect
      .poll(async () => (await phone.deliveries(id))[0]?.state, { timeout: LOOK_UP_MS })
      .toBe("scheduled");
    expect(buffer.posts).toHaveLength(1);
  },
  LOOK_UP_MS + 20_000,
);

test.concurrent(
  "a server that is killed while it publishes does not publish again",
  async ({ world, expect }) => {
    const { server, buffer } = world;
    const phone = await world.connected();
    const x = await channel(phone, "buffer", "twitter");
    // Buffer has the post, and the server still waits for the answer.
    buffer.trouble = "hang";
    const id = await draft(phone, "Crash", [[x]]);
    await publishAll(phone, id, inAnHour(), [x]);
    await expectSoon(() => expect(buffer.posts).toHaveLength(1));
    await server.kill("SIGKILL");
    await server.run();
    phone.goOnline();
    await expectStates(phone, id, "unknown");
    await expect
      .poll(async () => (await phone.deliveries(id))[0]?.state, { timeout: LOOK_UP_MS })
      .toBe("scheduled");
    expect(buffer.posts).toHaveLength(1);
  },
  LOOK_UP_MS + 20_000,
);
