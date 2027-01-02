import { afterEach, beforeEach, expect, test } from "vitest";
import { now } from "../src/publish/time";
import type { Reschedule } from "../src/sync/db";
import { saveAltText } from "../src/sync/mutations";
import { FakeMastodon } from "./fakes/mastodon";
import { expectSoon } from "./harness";
import {
  attach,
  changeTime,
  channel,
  draft,
  expectStates,
  inAnHour,
  PNG,
  publishAll,
  shownOf,
  takeBack,
  World,
} from "./world";

let world: World;

beforeEach(async () => {
  world = await World.start();
});
afterEach(() => world.stop());

/** What an account of the Mastodon published, the oldest one first. */
const texts = () => world.mastodon.toots.map(({ text }) => text);

test("an account is only stored with a token that is good enough", async () => {
  const phone = await world.device();
  await expect(world.account(phone, "wrong")).rejects.toThrow(
    /Mastodon does not accept this access token/,
  );
  world.mastodon.tokens.set("weak", { account: "101", application: "Piggy", scopes: ["profile"] });
  await expect(world.account(phone, "weak")).rejects.toThrow(
    /read:statuses, write:statuses, write:media/,
  );
  expect(await phone.call("GET", "/api/accounts")).toEqual([]);

  const acme = await world.account(phone);
  expect(acme).toMatchObject({ service: "direct", platform: "mastodon", state: "ready" });
  expect([acme.name, acme.handle, acme.text_limit]).toEqual(["Acme", "acme@127.0.0.1", 500]);
  const bakery = await world.account(phone, "bakery-token");
  const accounts = await phone.call("GET", "/api/accounts");
  expect(accounts).toMatchObject([
    { channel: acme.id, network: "mastodon", error: null },
    { channel: bakery.id },
  ]);
  expect(JSON.stringify(accounts)).not.toContain("token");
});

test("a post with an image goes out on Mastodon and through Buffer at once", async () => {
  const phone = await world.connected();
  const [mastodon, x] = [await world.account(phone), await channel(phone, "buffer", "twitter")];
  const id = await draft(phone, "Hello <world> & all", [[mastodon], [x]]);
  const media = await attach(phone, id);
  await saveAltText(phone.db, media, id, "", "A pig");
  await publishAll(phone, id, null, [mastodon, x]);
  // Only Buffer has to be asked what became of it.
  await expectStates(phone, id, "published", "scheduled");

  const [toot] = world.mastodon.toots;
  expect(toot).toMatchObject({ account: "101", text: "Hello <world> & all" });
  expect(toot?.files).toMatchObject([{ mime: "image/png", description: "A pig", content: PNG }]);
  expect(world.buffer.published("twitter")).toHaveLength(1);
  const deliveries = await phone.deliveries(id);
  const url = deliveries.find((delivery) => delivery.channel === mastodon.id)?.url;
  expect(url).toBe("https://mastodon.example/@acme/1");
});

test("every account on the same network gets the post once", async () => {
  const phone = await world.device();
  const other = new FakeMastodon();
  await other.start();
  try {
    other.accounts = [{ id: "7", username: "cafe", display_name: "The Café" }];
    other.tokens.set("cafe-token", {
      account: "7",
      application: "Piggy",
      scopes: ["write", "read"],
    });
    const form = { network: "mastodon", server: other.url, token: "cafe-token" };
    const channels = [
      await world.account(phone),
      await world.account(phone, "bakery-token"),
      await world.connect(phone, form),
      await world.blueskyAccount(phone),
      await world.blueskyAccount(phone, "bakery.example.com", "bake-bake-bake-bake"),
      await world.byHand(phone, "x"),
      await world.connect(phone, { network: "x", name: "Café" }, "/api/channels"),
    ];
    expect(new Set(channels.map(({ label }) => label)).size).toBe(channels.length);
    const id = await draft(
      phone,
      "Fresh bread",
      channels.map((one) => [one]),
    );
    await publishAll(phone, id, null, channels);
    const [done, asked] = ["published", "unknown"] as const;
    await expectStates(phone, id, done, done, done, done, done, asked, asked);
  } finally {
    await other.stop();
  }
  expect(world.mastodon.toots.map(({ account }) => account).sort()).toEqual(["101", "102"]);
  expect(other.toots).toMatchObject([{ account: "7", text: "Fresh bread" }]);
  for (const did of ["did:plc:acmeacmeacmeacmeacmeacme", "did:plc:bakerybakerybakerybakery"]) {
    expect(world.bluesky.posts(did)).toMatchObject([{ record: { text: "Fresh bread" } }]);
  }
});

test("a video goes out once the server has converted it", async () => {
  const phone = await world.device();
  const mastodon = await world.account(phone);
  const id = await draft(phone, "Look", [[mastodon]]);
  await attach(phone, id, "video/mp4");
  await publishAll(phone, id, null, [mastodon]);
  // Piggy asks for the video every three seconds.
  await expect
    .poll(async () => (await phone.deliveries(id))[0]?.state, { timeout: 15_000 })
    .toBe("published");
  expect(world.mastodon.toots).toMatchObject([{ files: [{ mime: "video/mp4" }] }]);
  expect(world.mastodon.count("GET /api/v1/media/")).toBe(2);
});

test("a link counts as 23 characters, and a mention without its server", async () => {
  const phone = await world.device();
  const mastodon = await world.account(phone);
  // Both have exactly the 500 characters that fit.
  const link = `${"a".repeat(476)} https://example.com/${"long/".repeat(20)}`;
  const mention = `${"a".repeat(492)} @bakery@${"long.".repeat(20)}example`;
  const id = await draft(phone, link, [[mastodon]]);
  await phone.write(id, link, mention);
  await publishAll(phone, id, null, [mastodon]);
  await expectStates(phone, id, "published");
  expect(texts()).toEqual([link, mention]);
});

test("the posts of a thread answer each other", async () => {
  const phone = await world.device();
  const mastodon = await world.account(phone);
  const id = await draft(phone, "One", [
    [mastodon, { spoiler_text: "Pigs", visibility: "unlisted" }],
  ]);
  await phone.write(id, "One", "Two", "Three");
  await publishAll(phone, id, null, [mastodon]);
  await expectStates(phone, id, "published");
  const common = { warning: "Pigs", visibility: "unlisted" };
  expect(world.mastodon.toots).toMatchObject([
    { ...common, id: "1", text: "One", reply_to: null },
    { ...common, id: "2", text: "Two", reply_to: "1" },
    { ...common, id: "3", text: "Three", reply_to: "2" },
  ]);
});

test("an album and the rest of its thread go to a private group on Telegram", async () => {
  const phone = await world.device();
  const token = "123456:acme-token";
  const found = await phone.call("POST", "/api/accounts/telegram/chats", { token });
  const [news, friends] = found.chats;
  expect(news).toMatchObject({ name: "Acme News", is_channel: true });
  expect(friends).toMatchObject({ handle: null, is_channel: false });
  const group = await world.chat(phone, friends.chat);
  expect(group).toMatchObject({ platform: "telegram", name: "Friends of Acme", state: "ready" });
  expect(JSON.stringify(await phone.call("GET", "/api/accounts"))).not.toContain("acme-token");

  const caption = "🐷".repeat(1024);
  const id = await draft(phone, caption, [[group]]);
  await attach(phone, id);
  await attach(phone, id);
  await phone.write(id, caption, "And no more");
  await publishAll(phone, id, null, [group]);
  await expectStates(phone, id, "published");
  const file = { mime: "image/png", content: PNG };
  const album = world.telegram.messages[0]?.album;
  expect(album).toBeTruthy();
  expect(world.telegram.messages).toMatchObject([
    { id: 1, text: caption, reply_to: null, file, album },
    { id: 2, text: "", reply_to: null, file, album },
    { id: 3, text: "And no more", reply_to: 1, file: null, album: null },
  ]);
  const [delivery] = await phone.deliveries(id);
  expect(delivery).toMatchObject({ parts: ["1", "3"], url: "https://t.me/c/1000000002/1" });
});

test("a thread with images goes to a channel on Discord", async () => {
  const phone = await world.device();
  const token = "acme-token";
  const found = await phone.call("POST", "/api/accounts/discord/channels", { token });
  expect(found.channels).toMatchObject([
    { name: "#news", server: "Acme" },
    { name: "#announcements", server: "Acme" },
  ]);
  expect(found.invitation).toMatch(/^https:\/\/discord\.com\/oauth2\/authorize\?client_id=800&/);
  await expect(world.room(phone, "203")).rejects.toThrow(/The bot cannot see this channel/);
  const news = await world.room(phone);
  expect(news).toMatchObject({ platform: "discord", name: "Acme #news", handle: "Acme Piggy" });
  expect(JSON.stringify(await phone.call("GET", "/api/accounts"))).not.toContain(token);

  const id = await draft(phone, "Two pigs", [[news, { disable_notification: true }]]);
  const media = await attach(phone, id);
  await saveAltText(phone.db, media, id, "", "A pig");
  await attach(phone, id);
  await phone.write(id, "Two pigs", "And no more");
  await publishAll(phone, id, null, [news]);
  await expectStates(phone, id, "published");
  const [first, second] = world.discord.messages;
  const file = { mime: "image/png", content: PNG };
  expect(world.discord.messages).toMatchObject([
    {
      text: "Two pigs",
      reply_to: null,
      flags: 1 << 12,
      files: [
        { ...file, description: "A pig" },
        { ...file, description: "" },
      ],
    },
    { text: "And no more", reply_to: first?.id, files: [] },
  ]);
  const [delivery] = await phone.deliveries(id);
  const url = `https://discord.com/channels/100/200/${first?.id}`;
  expect(delivery).toMatchObject({ parts: [first?.id, second?.id], url });
});

test("a thread that stops in the middle says what is missing", async () => {
  const phone = await world.device();
  const mastodon = await world.account(phone);
  const id = await draft(phone, "One", [[mastodon]]);
  await phone.write(id, "One", "Two, with more words");
  // The administrator of the server has changed the limit since.
  world.mastodon.maxCharacters = 10;
  await publishAll(phone, id, null, [mastodon]);
  await expectStates(phone, id, "published");
  const [delivery] = await phone.deliveries(id);
  expect(delivery).toMatchObject({ parts: ["1"], url: "https://mastodon.example/@acme/1" });
  expect(delivery?.error).toMatch(/^The thread stopped after 1 of its 2 posts/);
  expect(texts()).toEqual(["One"]);
});

test("a scheduled post goes out on time, without Buffer and Postiz", async () => {
  const phone = await world.device();
  const mastodon = await world.account(phone);
  const id = await draft(phone, "On time", [[mastodon]]);
  const at = now() + 3;
  await publishAll(phone, id, at, [mastodon]);
  await expectStates(phone, id, "pending");
  expect(texts()).toEqual([]);
  await expectStates(phone, id, "published");
  const [toot] = world.mastodon.toots;
  expect(toot?.createdAt.getTime()).toBeGreaterThanOrEqual(at * 1000);
  expect(toot?.createdAt.getTime()).toBeLessThan((at + 2) * 1000);
  expect([...world.buffer.requests, ...world.postiz.requests]).toEqual([]);
});

test("a post that was due while Piggy was down goes out after the start", async () => {
  const phone = await world.device();
  const mastodon = await world.account(phone);
  const id = await draft(phone, "A bit late", [[mastodon]]);
  const at = now() + 2;
  await publishAll(phone, id, at, [mastodon]);
  await expectStates(phone, id, "pending");
  await world.server.kill();
  await expectSoon(() => expect(now()).toBeGreaterThan(at));
  await world.server.run();
  phone.goOnline();
  await expectStates(phone, id, "published");
  expect(texts()).toEqual(["A bit late"]);
});

test("a scheduled post can be taken back, edited and scheduled again", async () => {
  const phone = await world.device();
  const mastodon = await world.account(phone);
  const id = await draft(phone, "Too early", [[mastodon]]);
  await publishAll(phone, id, inAnHour(), [mastodon]);
  await expectStates(phone, id, "pending");
  const before = world.mastodon.requests.length;
  await takeBack(phone, id, [mastodon]);
  await expectStates(phone, id, "canceled");
  // Mastodon never heard of it.
  expect(world.mastodon.requests).toHaveLength(before);

  await phone.write(id, "Better");
  await publishAll(phone, id, null, [mastodon]);
  await expectStates(phone, id, "published");
  expect(texts()).toEqual(["Better"]);
});

test("a post that gets another time goes out once, and only then", async () => {
  const [phone, laptop] = [await world.device(), await world.device()];
  const mastodon = await world.account(phone);
  const id = await draft(phone, "Later", [[mastodon]]);
  const old = now() + 2;
  await publishAll(phone, id, old, [mastodon]);
  await expectStates(laptop, id, "pending");
  await changeTime(laptop, id, old + 2);
  await expectSoon(async () =>
    expect(await phone.deliveries(id)).toMatchObject([{ due_at: old + 2 }]),
  );
  await expectSoon(() => expect(now()).toBeGreaterThan(old));
  await expectStates(phone, id, "pending");
  expect(texts()).toEqual([]);
  await expectStates(phone, id, "published");
  await expectStates(laptop, id, "published");
  expect(texts()).toEqual(["Later"]);
  expect(world.mastodon.toots[0]?.createdAt.getTime()).toBeGreaterThanOrEqual((old + 2) * 1000);
  expect([await phone.db.failures.count(), await laptop.db.failures.count()]).toEqual([0, 0]);
});

test("a scheduled post that goes out now does not go out again at its old time", async () => {
  const phone = await world.device();
  const [mastodon, linkedin] = [await world.account(phone), await world.byHand(phone)];
  const id = await draft(phone, "Now after all", [[mastodon], [linkedin]]);
  const old = now() + 3;
  await publishAll(phone, id, old, [mastodon, linkedin]);
  await expectStates(phone, id, "pending", "pending");
  await changeTime(phone, id, null);
  await expectStates(phone, id, "published", "unknown");
  expect(world.mastodon.toots[0]?.createdAt.getTime()).toBeLessThan(old * 1000);
  await expectSoon(() => expect(now()).toBeGreaterThan(old));
  await expectStates(phone, id, "published", "unknown");
  expect(texts()).toEqual(["Now after all"]);
  expect(await phone.db.failures.count()).toBe(0);
});

test("a scheduled post that should have gone out long ago, while the device was offline, does not go out at its old time either", async () => {
  const phone = await world.device();
  const mastodon = await world.account(phone);
  const id = await draft(phone, "Too late", [[mastodon]]);
  const old = now() + 3;
  await publishAll(phone, id, old, [mastodon]);
  await expectStates(phone, id, "pending");
  phone.goOffline();
  await changeTime(phone, id, null);
  await phone.db.outbox.toCollection().modify(({ change }) => {
    (change as Reschedule).requested_at -= 16 * 60_000;
  });
  phone.goOnline();
  await expectStates(phone, id, "failed");
  await expectSoon(() => expect(now()).toBeGreaterThan(old));
  await expectStates(phone, id, "failed");
  expect(texts()).toEqual([]);
});

test("everything that is planned offline gets to the server in the end", async () => {
  const phone = await world.device();
  const mastodon = await world.account(phone);
  phone.goOffline();
  const [moved, stopped] = [
    await draft(phone, "Moved", [[mastodon]]),
    await draft(phone, "Stopped", [[mastodon]]),
  ];
  const at = now() + 7200;
  for (const id of [moved, stopped]) {
    await publishAll(phone, id, inAnHour(), [mastodon]);
    await changeTime(phone, id, at);
    expect(await shownOf(phone, id)).toMatchObject([{ state: "waiting", due_at: at }]);
  }
  phone.goOnline();
  await expectStates(phone, moved, "pending");
  await expectStates(phone, stopped, "pending");

  phone.goOffline();
  await changeTime(phone, stopped, at + 60);
  await takeBack(phone, stopped, [mastodon]);
  await changeTime(phone, moved, at + 60);
  await changeTime(phone, moved, at + 120);
  expect(await shownOf(phone, moved)).toMatchObject([{ state: "pending", due_at: at + 120 }]);
  phone.goOnline();
  await phone.sent();
  await expectStates(phone, stopped, "canceled");
  expect(await phone.deliveries(moved)).toMatchObject([{ state: "pending", due_at: at + 120 }]);
  expect(await phone.db.failures.count()).toBe(0);
});

test("a post that the server only has for one account moves as a whole", async () => {
  const phone = await world.device();
  const acme = await world.account(phone);
  const bakery = await world.account(phone, "bakery-token");
  const id = await draft(phone, "Both", [[acme], [bakery]]);
  await publishAll(phone, id, inAnHour(), [acme]);
  await expectStates(phone, id, "pending");
  phone.goOffline();
  await publishAll(phone, id, inAnHour(), [bakery]);
  const at = now() + 7200;
  await changeTime(phone, id, at);
  phone.goOnline();
  await expectStates(phone, id, "pending", "pending");
  await phone.sent();
  const moved = { state: "pending", due_at: at };
  expect(await phone.deliveries(id)).toMatchObject([moved, moved]);
  expect(await phone.db.failures.count()).toBe(0);
});

test("only the last time counts that the user chose offline", async () => {
  const phone = await world.device();
  const acme = await world.account(phone);
  const bakery = await world.account(phone, "bakery-token");
  const id = await draft(phone, "Both", [[acme], [bakery]]);
  await publishAll(phone, id, inAnHour(), [acme]);
  await expectStates(phone, id, "pending");
  phone.goOffline();
  // By the time the phone is online again, the first one has passed.
  await changeTime(phone, id, now() - 3600);
  await publishAll(phone, id, inAnHour(), [bakery]);
  const at = now() + 7200;
  await changeTime(phone, id, at);
  phone.goOnline();
  await expectStates(phone, id, "pending", "pending");
  await phone.sent();
  const moved = { state: "pending", due_at: at };
  expect(await phone.deliveries(id)).toMatchObject([moved, moved]);
  expect(await phone.db.failures.count()).toBe(0);
});

test("a new time that arrives after the old one changes nothing, and the user is told", async () => {
  const phone = await world.device();
  const mastodon = await world.account(phone);
  const id = await draft(phone, "On time", [[mastodon]]);
  await publishAll(phone, id, now() + 2, [mastodon]);
  await expectStates(phone, id, "pending");
  phone.goOffline();
  await changeTime(phone, id, inAnHour());
  await expectSoon(() => expect(texts()).toEqual(["On time"]));
  phone.goOnline();
  await expectStates(phone, id, "published");
  await phone.sent();
  const error = "The post is already published on Mastodon, so its time was not changed.";
  expect(await phone.db.failures.toArray()).toMatchObject([
    { error, change: { type: "reschedule" } },
  ]);
  expect(texts()).toEqual(["On time"]);
});

test("a restored backup does not bring back the old time of a post", async () => {
  const phone = await world.device();
  const mastodon = await world.account(phone);
  const id = await draft(phone, "Once", [[mastodon]]);
  await publishAll(phone, id, inAnHour(), [mastodon]);
  await expectStates(phone, id, "pending");
  world.server.backUp();
  const at = now() + 7200;
  await changeTime(phone, id, at);
  await phone.sent();
  phone.goOffline();
  await world.server.restoreBackup();
  phone.cookie = await world.server.signIn();
  phone.goOnline();
  await expectSoon(async () => {
    const laptop = await phone.call("GET", "/api/sync/pull?since=0");
    const deliveries = laptop.rows.filter(
      ({ entity }: { entity: string }) => entity === "delivery",
    );
    expect(deliveries).toMatchObject([{ data: { state: "pending", due_at: at } }]);
  });
  await phone.sent();
  await changeTime(phone, id, now() + 1);
  await expectStates(phone, id, "published");
  expect(texts()).toEqual(["Once"]);
  expect(await phone.db.failures.count()).toBe(0);
});

test("a post waits for an account that is removed and added again", async () => {
  const phone = await world.device();
  const mastodon = await world.account(phone);
  const id = await draft(phone, "Still there", [[mastodon]]);
  const at = now() + 4;
  await publishAll(phone, id, at, [mastodon]);
  await expectStates(phone, id, "pending");
  await phone.call("DELETE", `/api/accounts/${mastodon.id}`);
  await expectSoon(async () => expect(await phone.channels()).toMatchObject([{ state: "gone" }]));
  await expectStates(phone, id, "pending");
  expect(await world.account(phone)).toMatchObject({ id: mastodon.id });
  await expectStates(phone, id, "published");
  expect(texts()).toEqual(["Still there"]);
  expect(now()).toBeGreaterThanOrEqual(at);
});

test("nothing goes out on an account that was removed", async () => {
  const phone = await world.device();
  const mastodon = await world.account(phone);
  const id = await draft(phone, "Never", [[mastodon]]);
  await publishAll(phone, id, now() + 2, [mastodon]);
  await expectStates(phone, id, "pending");
  await phone.call("DELETE", `/api/accounts/${mastodon.id}`);
  await expectStates(phone, id, "failed");
  expect(texts()).toEqual([]);
});
