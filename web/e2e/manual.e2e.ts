import { afterEach, beforeEach, expect, test } from "vitest";
import { now } from "../src/publish/time";
import { resolveDelivery } from "../src/sync/mutations";
import { type Device, expectSoon } from "./harness";
import {
  attach,
  changeTime,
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

const PAGE = "https://www.linkedin.com/feed/update/1";

/** The user says that the post is published on every channel that waits for them, the way the page does. */
async function sayPosted(device: Device, id: string, url?: string) {
  for (const one of (await shownOf(device, id)).filter(({ state }) => state !== "published")) {
    await resolveDelivery(device.db, id, one, true, url);
  }
}

/** The deliveries wait for the user, and nothing is wrong with them. */
async function expectAsked(device: Device, id: string) {
  await expectStates(device, id, "unknown");
  await expectSoon(async () =>
    expect(await device.deliveries(id)).toMatchObject([{ error: null, check_at: null }]),
  );
}

test("a post waits for the user on every device until one of them says that it is out", async () => {
  const [phone, laptop] = [await world.device(), await world.device()];
  const [linkedin, mastodon] = [await world.byHand(phone), await world.account(phone)];
  const id = await draft(laptop, "Fresh bread", [[linkedin], [mastodon]]);
  const media = await attach(laptop, id);
  await laptop.sent();
  await publishAll(laptop, id, now() + 1, [linkedin, mastodon]);
  for (const device of [phone, laptop]) {
    await expectStates(device, id, "published", "unknown");
  }
  // The phone has everything that it takes to publish it.
  const asked = (await phone.deliveries(id)).find((one) => one?.channel === linkedin.id);
  expect(asked?.content.segments).toMatchObject([{ text: "Fresh bread", media: [{ id: media }] }]);
  const file = await phone.fetch(`/api/media/${media}`);
  expect(Buffer.from(await file.arrayBuffer())).toEqual(PNG);

  // Without a connection, the answer waits in the browser.
  phone.goOffline();
  await sayPosted(phone, id, PAGE);
  expect((await laptop.deliveries(id)).map((one) => one?.state)).toContain("unknown");
  phone.goOnline();
  for (const device of [phone, laptop]) {
    await expectStates(device, id, "published", "published");
    expect((await device.deliveries(id)).map((one) => one?.url)).toContain(PAGE);
  }
  // The laptop says it again, and hears what the phone said.
  laptop.goOffline();
  await resolveDelivery(laptop.db, id, asked ?? { channel: "", request: "" }, true);
  laptop.goOnline();
  await laptop.sent();
  expect((await laptop.deliveries(id)).map((one) => one?.url)).toContain(PAGE);
});

test("a post can be published by hand before the server has heard of it", async () => {
  const [phone, laptop] = [await world.device(), await world.device()];
  const linkedin = await world.byHand(phone);
  const id = await draft(phone, "Fresh bread", [[linkedin]]);
  const changed = await draft(phone, "Fresh cake", [[linkedin]]);
  await phone.sent();
  await expectSoon(async () => expect(await laptop.texts(changed)).toEqual(["Fresh cake"]));
  phone.goOffline();
  for (const post of [id, changed]) {
    await publishAll(phone, post, null, [linkedin]);
    await sayPosted(phone, post);
  }
  await laptop.write(changed, "Fresh rolls");
  await laptop.sent();
  phone.goOnline();
  await phone.sent();
  for (const device of [phone, laptop]) {
    await expectStates(device, id, "published");
    await expectStates(device, changed, "published");
  }
  // That is what the user has published, and not what the other device has made of it.
  const [delivery] = await laptop.deliveries(changed);
  expect(delivery?.content.segments).toMatchObject([{ text: "Fresh cake" }]);
});

test("a post can be moved and published by hand while the server asks for it at the old time", async () => {
  const [phone, laptop] = [await world.device(), await world.device()];
  const linkedin = await world.byHand(phone);
  const id = await draft(phone, "Fresh bread", [[linkedin]]);
  await publishAll(phone, id, now() + 3, [linkedin]);
  await expectStates(phone, id, "pending");
  phone.goOffline();
  await changeTime(phone, id, now() + 4);
  await expectAsked(laptop, id);
  await sayPosted(phone, id, PAGE);
  phone.goOnline();
  for (const device of [phone, laptop]) {
    await expectStates(device, id, "published");
    expect(await device.deliveries(id)).toMatchObject([{ url: PAGE }]);
  }
  expect(await phone.db.failures.toArray()).toMatchObject([
    { error: "It is time to post this on LinkedIn already, so its time was not changed." },
  ]);
});

test("a post is published by hand before another device has given it a later time", async () => {
  const [phone, laptop] = [await world.device(), await world.device()];
  const linkedin = await world.byHand(phone);
  const id = await draft(phone, "Fresh bread", [[linkedin]]);
  await publishAll(phone, id, now() + 2, [linkedin]);
  await expectStates(laptop, id, "pending");
  await expectStates(phone, id, "pending");
  phone.goOffline();
  await changeTime(laptop, id, inAnHour());
  await laptop.sent();
  await sayPosted(phone, id, PAGE);
  phone.goOnline();
  for (const device of [phone, laptop]) {
    await expectStates(device, id, "published");
  }
  expect(await phone.db.failures.toArray()).toEqual([]);
});

test("who decides against one channel without a connection still moves the other one", async () => {
  const phone = await world.device();
  const [linkedin, mastodon] = [await world.byHand(phone), await world.account(phone)];
  const channels = [linkedin, mastodon];
  const posts = [];
  for (const unwanted of channels) {
    const id = await draft(phone, "Fresh bread", [[linkedin], [mastodon]]);
    await publishAll(phone, id, inAnHour(), channels);
    await expectStates(phone, id, "pending", "pending");
    posts.push({ id, unwanted });
  }
  phone.goOffline();
  for (const { id, unwanted } of posts) {
    await changeTime(phone, id, now() - 1);
    await takeBack(phone, id, [unwanted]);
  }
  phone.goOnline();
  const [withoutLinkedin, withoutMastodon] = posts;
  await expectStates(phone, withoutLinkedin?.id ?? "", "canceled", "published");
  await expectStates(phone, withoutMastodon?.id ?? "", "canceled", "unknown");
  expect(await phone.db.failures.toArray()).toEqual([]);
});

test("a post that was due while Piggy was off still waits for the user", async () => {
  const phone = await world.device();
  const linkedin = await world.byHand(phone);
  const id = await draft(phone, "Fresh bread", [[linkedin]]);
  await publishAll(phone, id, inAnHour(), [linkedin]);
  await expectStates(phone, id, "pending");
  await world.server.kill("SIGKILL");
  const yesterday = now() - 86_400;
  world.server.sql(`UPDATE delivery SET due_at = ${yesterday}, check_at = ${yesterday}`);
  await world.server.run();
  phone.goOnline();
  await expectAsked(phone, id);
});

test("the user decides against a post, and publishes it later after all", async () => {
  const [phone, laptop] = [await world.device(), await world.device()];
  const linkedin = await world.byHand(phone);
  const id = await draft(phone, "Fresh bread", [[linkedin]]);
  await publishAll(phone, id, null, [linkedin]);
  await expectAsked(laptop, id);
  await takeBack(laptop, id, [linkedin]);
  for (const device of [phone, laptop]) {
    await expectStates(device, id, "canceled");
  }
  await phone.write(id, "Fresh cake");
  await publishAll(phone, id, null, [linkedin]);
  await expectAsked(laptop, id);
  await sayPosted(laptop, id);
  await expectStates(phone, id, "published");
  const [delivery] = await phone.deliveries(id);
  expect(delivery?.content.segments).toMatchObject([{ text: "Fresh cake" }]);
});

test("a restored backup does not ask for a post that the user has published, or does not want any more", async () => {
  const phone = await world.device();
  const linkedin = await world.byHand(phone);
  const id = await draft(phone, "Fresh bread", [[linkedin]]);
  const unwanted = await draft(phone, "Fresh cake", [[linkedin]]);
  for (const post of [id, unwanted]) {
    await publishAll(phone, post, null, [linkedin]);
    await expectAsked(phone, post);
  }
  world.server.backUp();
  await sayPosted(phone, id, PAGE);
  await expectStates(phone, id, "published");
  await takeBack(phone, unwanted, [linkedin]);
  await expectStates(phone, unwanted, "canceled");

  await world.server.restoreBackup();
  phone.goOnline();
  const laptop = await world.device();
  for (const device of [laptop, phone]) {
    await expectStates(device, id, "published");
    await expectStates(device, unwanted, "canceled");
  }
  expect(await laptop.deliveries(id)).toMatchObject([{ url: PAGE }]);
});
