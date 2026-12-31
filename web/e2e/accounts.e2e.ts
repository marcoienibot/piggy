import { afterEach, beforeEach, expect, test } from "vitest";
import { now } from "../src/publish/time";
import { saveAltText } from "../src/sync/mutations";
import { expectSoon } from "./harness";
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
