import { afterEach, beforeEach, expect, test } from "vitest";
import { now } from "../src/publish/time";
import { FakePush } from "./fakes/push";
import type { Device } from "./harness";
import { draft, expectStates, publishAll, World } from "./world";

let world: World;
let push: FakePush;

beforeEach(async () => {
  world = await World.start();
  push = new FakePush();
  await push.start();
});
afterEach(async () => {
  await world.stop();
  await push.stop();
});

const PATH = "/api/notifications";

async function turnOn(device: Device) {
  const { key } = await device.call("GET", PATH);
  await device.call("PUT", PATH, push.subscribe(key));
}

/** A post fails on every channel after the user has closed Piggy. Returns its id. */
async function failLater(device: Device, text: string) {
  const channels = [await world.account(device), await world.blueskyAccount(device)];
  const id = await draft(
    device,
    text,
    channels.map((channel) => [channel]),
  );
  await publishAll(device, id, now() + 2, channels);
  await expectStates(device, id, "pending", "pending");
  device.stop();
  world.mastodon.trouble = "refuse";
  world.bluesky.trouble = "refuse";
  return id;
}

const about = (id: string, body: string) => ({
  title: "Not published on Mastodon and Bluesky",
  body,
  tag: id,
  path: `/drafts/${id}`,
});

const arrive = (...messages: object[]) =>
  expect.poll(() => push.messages, { timeout: 15_000 }).toEqual(messages);

test("a browser gets one message about a post that fails while Piggy is closed", async () => {
  const phone = await world.device();
  await turnOn(phone);
  const first = about(await failLater(phone, "Fresh bread"), "Fresh bread");
  await arrive(first);

  // It does not come again after a crash.
  await world.server.kill("SIGKILL");
  await world.server.run();
  const second = about(await failLater(await world.device(), "Fresh cake"), "Fresh cake");
  await arrive(first, second);
});

test("the user hears that it is time to publish a post by hand", async () => {
  const phone = await world.device();
  await turnOn(phone);
  const channels = [await world.byHand(phone), await world.byHand(phone, "x")];
  const id = await draft(
    phone,
    "Fresh bread",
    channels.map((channel) => [channel]),
  );
  await publishAll(phone, id, now() + 2, channels);
  await expectStates(phone, id, "pending", "pending");
  phone.stop();
  await arrive({ ...about(id, "Fresh bread"), title: "Time to post on LinkedIn and X" });
});

test("a browser that has turned them off in its own settings is forgotten", async () => {
  const phone = await world.device();
  await turnOn(phone);
  push.isGone = true;
  await failLater(phone, "Fresh bread");
  const endpoint = async () => (await phone.call("GET", PATH)).endpoint;
  await expect.poll(endpoint, { timeout: 15_000 }).toBeNull();
  expect(push.count("/push/phone")).toBe(1);
});
