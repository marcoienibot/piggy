import { afterEach, beforeEach, expect, test } from "vitest";
import { loadPeople } from "../src/people/people";
import { newId } from "../src/sync/ids";
import { savePerson } from "../src/sync/mutations";
import { expectSoon } from "./harness";
import { channel, draft, expectStates, publishAll, World } from "./world";

let world: World;

beforeEach(async () => {
  world = await World.start();
});
afterEach(() => world.stop());

test("every network gets what the address book has for it", async () => {
  const phone = await world.connected();
  const laptop = await world.device();
  const [bluesky, mastodon, linkedin] = [
    await world.blueskyAccount(phone),
    await world.account(phone),
    await channel(phone, "buffer", "linkedin"),
  ];
  const bakery = newId();
  const texts = { bluesky: "@bakery.example.com", mastodon: "@bakery@social.example.com" };
  await savePerson(laptop.db, bakery, { name: "The Bakery", texts, is_new: true });
  await expectSoon(async () => expect(await loadPeople(phone.db)).toHaveLength(1));

  const text = "Fresh bread 🥐 from @{the bakery}!";
  const sent = await draft(phone, text, [[bluesky], [mastodon], [linkedin]]);
  await publishAll(phone, sent, null, [bluesky, mastodon, linkedin]);
  await expectStates(phone, sent, "published", "published", "scheduled");
  const [skeet] = world.bluesky.posts("did:plc:acmeacmeacmeacmeacmeacme");
  expect(skeet?.record).toMatchObject({
    text: "Fresh bread 🥐 from @bakery.example.com!",
    facets: [{ features: [{ did: "did:plc:bakerybakerybakerybakery" }] }],
  });
  expect(world.mastodon.toots.at(-1)?.text).toBe("Fresh bread 🥐 from @bakery@social.example.com!");
  const [post] = world.buffer.published("linkedin");
  expect(post?.input.text).toBe("Fresh bread 🥐 from The Bakery!");

  // The user did not see the new handle here, so the server does not publish it.
  phone.goOffline();
  await savePerson(laptop.db, bakery, { texts: { mastodon: "@bread@social.example.com" } });
  await laptop.sent();
  const old = await draft(phone, "Hello @{The Bakery}", [[mastodon]]);
  await publishAll(phone, old, null, [mastodon]);
  phone.goOnline();
  await expectStates(phone, old, "failed");
  expect((await phone.deliveries(old))[0]?.error).toMatch(
    /^This post was changed on another device/,
  );
  expect(world.mastodon.toots).toHaveLength(1);
});
