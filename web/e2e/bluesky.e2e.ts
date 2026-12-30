import { afterEach, beforeEach, expect, test } from "vitest";
import { saveAltText } from "../src/sync/mutations";
import { attach, channel, draft, expectStates, publishAll, World } from "./world";

const ACME = "did:plc:acmeacmeacmeacmeacmeacme";
const BAKERY = "did:plc:bakerybakerybakerybakery";
const LOG_IN = "POST /xrpc/com.atproto.server.createSession";
const POST = "POST /xrpc/com.atproto.repo.applyWrites";

let world: World;

beforeEach(async () => {
  world = await World.start();
});
afterEach(() => world.stop());

test("an account on Bluesky needs an app password, and stays signed in", async () => {
  const { bluesky, server } = world;
  const phone = await world.device();
  await expect(world.blueskyAccount(phone, "acme.example", "secret")).rejects.toThrow(
    /This is not an app password/,
  );
  await expect(world.blueskyAccount(phone, "nobody.example")).rejects.toThrow(
    /There is no account with the handle nobody\.example on Bluesky/,
  );
  await expect(world.blueskyAccount(phone, "acme.example", "bake-bake-bake-bake")).rejects.toThrow(
    /Bluesky does not accept this app password for acme\.example/,
  );
  expect(await phone.call("GET", "/api/accounts")).toEqual([]);

  const acme = await world.blueskyAccount(phone, "@Acme.example");
  expect(acme).toMatchObject({ platform: "bluesky", name: "Acme", handle: "acme.example" });
  const accounts = await phone.call("GET", "/api/accounts");
  expect(accounts).toMatchObject([{ network: "bluesky", handle: "acme.example", error: null }]);
  expect(JSON.stringify(accounts)).not.toContain("acme-acme");

  // Bluesky only allows a few logins a day.
  const logins = bluesky.count(LOG_IN);
  bluesky.expire();
  const id = await draft(phone, "Still signed in", [[acme]]);
  await publishAll(phone, id, null, [acme]);
  await expectStates(phone, id, "published");
  await server.kill();
  await server.run();
  phone.goOnline();
  bluesky.expire();
  expect(await phone.call("POST", `/api/accounts/${acme.id}/refresh`)).toMatchObject({
    error: null,
  });
  expect(bluesky.count(LOG_IN)).toBe(logins);
});

test("a thread goes out on Bluesky with everything in it, and through Buffer", async () => {
  const phone = await world.connected();
  const [bluesky, x] = [
    await world.blueskyAccount(phone),
    await channel(phone, "buffer", "twitter"),
  ];
  const text =
    "Größe für @bakery.example.com: https://example.com/a/very/long/way/to/a/page #pigs 🐷";
  const settings = { replies: "followers", content_warning: "suggestive" };
  const id = await draft(phone, text, [[bluesky, settings], [x]]);
  const media = await attach(phone, id);
  await saveAltText(phone.db, media, id, "", "A pig");
  await phone.write(id, text, "Two", "Three");
  await publishAll(phone, id, null, [bluesky, x]);
  await expectStates(phone, id, "published", "scheduled");

  expect(world.bluesky.count(POST)).toBe(1);
  const posts = world.bluesky.posts(ACME);
  const shown = "Größe für @bakery.example.com: example.com/a/very/long/... #pigs 🐷";
  expect(posts.map(({ record }) => record.text)).toEqual([shown, "Two", "Three"]);
  const [first, second, third] = posts;
  // The fake checks that these are the places of the text, and that the answers fit together.
  expect(first?.record).toMatchObject({
    facets: [
      { features: [{ did: BAKERY }] },
      { features: [{ uri: "https://example.com/a/very/long/way/to/a/page" }] },
      { features: [{ tag: "pigs" }] },
    ],
    embed: { images: [{ alt: "A pig", aspectRatio: { width: 1, height: 1 } }] },
    labels: { values: [{ val: "sexual" }] },
  });
  expect(second?.record.reply).toMatchObject({ parent: { uri: first?.uri } });
  expect(third?.record.reply).toMatchObject({
    root: { uri: first?.uri },
    parent: { uri: second?.uri },
  });
  const gate = world.bluesky.records.get(first?.uri.replace("post", "threadgate") ?? "");
  expect(gate).toMatchObject({ allow: [{ $type: "app.bsky.feed.threadgate#followerRule" }] });

  const deliveries = await phone.deliveries(id);
  const delivery = deliveries.find((delivery) => delivery.channel === bluesky.id);
  expect(delivery?.parts).toEqual(posts.map(({ uri }) => uri));
  const key = first?.uri.split("/").at(-1);
  expect(delivery?.url).toBe(`https://bsky.app/profile/${ACME}/post/${key}`);
});

test("a video goes out on Bluesky once it is converted", async () => {
  const phone = await world.device();
  const bluesky = await world.blueskyAccount(phone);
  const id = await draft(phone, "", [[bluesky]]);
  await attach(phone, id, "video/mp4");
  await publishAll(phone, id, null, [bluesky]);
  // Piggy asks for the video every three seconds.
  await expect
    .poll(async () => (await phone.deliveries(id))[0]?.state, { timeout: 15_000 })
    .toBe("published");
  expect(world.bluesky.posts(ACME)).toMatchObject([
    { record: { text: "", embed: { $type: "app.bsky.embed.video" } } },
  ]);
  expect(world.bluesky.count("getJobStatus")).toBe(2);
});
