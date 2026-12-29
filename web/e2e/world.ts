import { check, clean, find, form, isOffered } from "piggy-rules";
import { expect } from "vitest";
import type { NamedChannel } from "../src/channels/useChannels";
import { deliveryFor, outgoing } from "../src/publish/content";
import { progressOf } from "../src/publish/progress";
import { now } from "../src/publish/time";
import { loadMediaOf } from "../src/publish/usePublishing";
import type { Delivery, Post, Settings } from "../src/sync/db";
import { newId } from "../src/sync/ids";
import { addChannel, publish, unschedule } from "../src/sync/mutations";
import type { FakeBuffer } from "./fakes/buffer";
import type { FakePostiz } from "./fakes/postiz";
import { startFakes } from "./fakes/seed";
import { Device, expectSoon, TestServer } from "./harness";

/** Piggy with a Buffer and a Postiz that only exist here. */
export class World {
  readonly server: TestServer;
  readonly buffer: FakeBuffer;
  readonly postiz: FakePostiz;
  readonly #devices: Device[] = [];

  private constructor(server: TestServer, buffer: FakeBuffer, postiz: FakePostiz) {
    this.server = server;
    this.buffer = buffer;
    this.postiz = postiz;
  }

  static async start() {
    const { buffer, postiz } = await startFakes();
    const server = await TestServer.start({
      PIGGY_BUFFER_API: buffer.url,
      PIGGY_BUFFER_UPLOADS: buffer.url,
    });
    return new World(server, buffer, postiz);
  }

  async stop() {
    for (const device of this.#devices) {
      device.stop();
      await device.db.delete();
    }
    await this.server.stop();
    await Promise.all([this.buffer.stop(), this.postiz.stop()]);
  }

  async device() {
    const device = await Device.signedIn(this.server);
    this.#devices.push(device);
    return device;
  }

  /** A device that knows all channels of both services. */
  async connected() {
    const { postiz } = this;
    const device = await this.device();
    await device.call("PUT", "/api/connections/buffer", { api_key: "buffer-key" });
    await device.call("PUT", "/api/connections/postiz", { api_key: postiz.key, url: postiz.url });
    await expectSoon(async () => expect(await device.channels()).toHaveLength(12));
    return device;
  }
}

export async function channel(
  device: Device,
  service: string,
  platform: string,
): Promise<NamedChannel> {
  const channels = await device.channels();
  const found = channels.find((one) => one.service === service && one.platform === platform);
  if (!found) {
    throw new Error(`There is no ${platform} in ${service}.`);
  }
  return found;
}

/** Writes a post for some channels. */
export async function draft(device: Device, text: string, channels: [NamedChannel, Settings?][]) {
  const id = newId();
  await device.write(id, text);
  for (const [{ id: channel }, settings = {}] of channels) {
    await addChannel(device.db, id, channel, settings);
  }
  return id;
}

/** Publishes what the device has now, the way the page does. */
export async function publishAll(
  device: Device,
  id: string,
  at: number | null,
  channels: NamedChannel[],
) {
  const post = (await device.post(id)) as Post;
  const media = await loadMediaOf(post, device.db);
  const rules = { check, clean, find, form, isOffered };
  const deliveries = channels.map((one) => deliveryFor(rules, one, outgoing(post, one), media));
  await publish(device.db, id, { at, deliveries });
}

/** Takes a post back, the way the page does. Returns what the server has to take back. */
export async function takeBack(device: Device, id: string, channels: NamedChannel[]) {
  const waiting = await device.db.outbox.where("[entity+row]").equals(["post", id]).toArray();
  const progress = progressOf(await device.deliveries(id), waiting);
  const chosen = progress.filter(({ channel }) => channels.some(({ id }) => id === channel));
  return unschedule(device.db, id, chosen);
}

export async function expectStates(device: Device, post: string, ...states: Delivery["state"][]) {
  await expectSoon(async () => {
    const deliveries = await device.deliveries(post);
    expect(deliveries.map((delivery) => delivery?.state).sort()).toEqual(states.toSorted());
  });
}

export const inAnHour = () => now() + 3600;
