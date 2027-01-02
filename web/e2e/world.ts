import * as rules from "piggy-rules";
import { expect, vi } from "vitest";
import type { NamedChannel } from "../src/channels/useChannels";
import { loadPeople, withPeople } from "../src/people/people";
import { deliveryFor } from "../src/publish/content";
import { progressOf } from "../src/publish/progress";
import { now } from "../src/publish/time";
import { loadMediaOf } from "../src/publish/usePublishing";
import { type Delivery, getRow, type Post, type Settings, view } from "../src/sync/db";
import { newId } from "../src/sync/ids";
import { addChannel, publish, reschedule, savePost, unschedule } from "../src/sync/mutations";
import type { FakeBluesky } from "./fakes/bluesky";
import type { FakeBuffer } from "./fakes/buffer";
import type { FakeDevto } from "./fakes/devto";
import type { FakeDiscord } from "./fakes/discord";
import type { FakeMastodon } from "./fakes/mastodon";
import type { FakePostiz } from "./fakes/postiz";
import { startFakes } from "./fakes/seed";
import type { FakeTelegram } from "./fakes/telegram";
import type { FakeWordPress } from "./fakes/wordpress";
import { Device, expectSoon, TestServer } from "./harness";

/** Piggy with a Buffer, a Postiz, and all the networks that it publishes to by itself, which only exist here. */
export class World {
  readonly server: TestServer;
  readonly buffer: FakeBuffer;
  readonly postiz: FakePostiz;
  readonly mastodon: FakeMastodon;
  readonly bluesky: FakeBluesky;
  readonly telegram: FakeTelegram;
  readonly discord: FakeDiscord;
  readonly devto: FakeDevto;
  readonly wordpress: FakeWordPress;
  readonly #devices: Device[] = [];

  private constructor(server: TestServer, fakes: Awaited<ReturnType<typeof startFakes>>) {
    this.server = server;
    this.buffer = fakes.buffer;
    this.postiz = fakes.postiz;
    this.mastodon = fakes.mastodon;
    this.bluesky = fakes.bluesky;
    this.telegram = fakes.telegram;
    this.discord = fakes.discord;
    this.devto = fakes.devto;
    this.wordpress = fakes.wordpress;
  }

  static async start() {
    const fakes = await startFakes();
    const server = await TestServer.start({
      PIGGY_BUFFER_API: fakes.buffer.url,
      PIGGY_BUFFER_UPLOADS: fakes.buffer.url,
      PIGGY_BLUESKY_API: fakes.bluesky.url,
      PIGGY_BLUESKY_DIRECTORY: fakes.bluesky.url,
      PIGGY_BLUESKY_VIDEO: fakes.bluesky.url,
      PIGGY_TELEGRAM_API: fakes.telegram.url,
      PIGGY_DISCORD_API: `${fakes.discord.url}/api/v10`,
      PIGGY_DEVTO_API: fakes.devto.url,
    });
    return new World(server, fakes);
  }

  async stop() {
    for (const device of this.#devices) {
      device.stop();
      await device.db.delete();
    }
    await this.server.stop();
    const { buffer, postiz, mastodon, bluesky, telegram, discord, devto, wordpress } = this;
    const fakes = [buffer, postiz, mastodon, bluesky, telegram, discord, devto, wordpress];
    await Promise.all(fakes.map((fake) => fake.stop()));
  }

  async device() {
    const device = await Device.signedIn(this.server);
    this.#devices.push(device);
    return device;
  }

  /** Connects an account of the Mastodon, which needs no service. */
  account(device: Device, token = "acme-token") {
    return this.connect(device, { network: "mastodon", server: this.mastodon.url, token });
  }

  /** Connects an account of the Bluesky. */
  blueskyAccount(device: Device, handle = "acme.example", password = "acme-acme-acme-acme") {
    return this.connect(device, { network: "bluesky", handle, password });
  }

  /** Connects a channel or group on Telegram. */
  chat(device: Device, chat = "@acmenews") {
    return this.connect(device, { network: "telegram", token: "123456:acme-token", chat });
  }

  /** Connects a channel of a server on Discord. */
  room(device: Device, channel = "200") {
    const link = `https://discord.com/channels/100/${channel}`;
    return this.connect(device, { network: "discord", token: "acme-token", link });
  }

  /** Connects an account of the Dev.to. */
  devtoAccount(device: Device, key = "acme-key") {
    return this.connect(device, { network: "devto", key });
  }

  /** Connects the site with WordPress as one of its users. */
  site(device: Device, name = "acme") {
    const { url, users } = this.wordpress;
    const { username, password } = users.find(({ username }) => username === name) ?? {};
    return this.connect(device, { network: "wordpress", server: url, username, password });
  }

  /** Adds a channel on which the user publishes by hand. */
  byHand(device: Device, network = "linkedin") {
    return this.connect(device, { network, name: "Bakery" }, "/api/channels");
  }

  /** `form` is what the user enters for a network. */
  async connect(device: Device, form: object, path = "/api/accounts"): Promise<NamedChannel> {
    const { channel } = await device.call("POST", path, form);
    return vi.waitFor(async () => {
      const found = (await device.channels()).find(({ id }) => id === channel);
      if (!found) {
        throw new Error("The channel of the account did not arrive.");
      }
      return found;
    }, 5_000);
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

export const PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
  "base64",
);

/** As much of a video as Piggy looks at. */
export const MP4 = Buffer.from("\0\0\0\x20ftypisom\0\0\x02\0isomiso2avc1mp41", "latin1");

/** Adds an image or a video to a post, like the composer does. */
export async function attach({ db }: Device, post: string, type = "image/png") {
  const media = newId();
  const file = new File([type === "image/png" ? PNG : MP4], "pig", { type });
  await db.blobs.put({ id: media, blob: file, name: file.name });
  const segments = view(await getRow(db, "post", post))?.segments ?? [];
  const withImage = segments.map((segment) => ({
    ...segment,
    media_ids: [...segment.media_ids, media],
  }));
  await savePost(db, post, segments, withImage);
  return media;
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
  const known = withPeople(rules, await loadPeople(device.db));
  const deliveries = channels.map((one) => deliveryFor(known, one, post, media));
  await publish(device.db, id, { at, deliveries });
}

/** Takes a post back, the way the page does. Returns what the server has to take back. */
export async function takeBack(device: Device, id: string, channels: NamedChannel[]) {
  const progress = await shownOf(device, id);
  const chosen = progress.filter(({ channel }) => channels.some(({ id }) => id === channel));
  return unschedule(device.db, id, chosen);
}

/** Gives a scheduled post another time, the way the page does. */
export async function changeTime(device: Device, id: string, at: number | null) {
  await reschedule(device.db, id, await shownOf(device, id), at);
}

/** What the page shows about a post on each channel. */
export async function shownOf(device: Device, id: string) {
  const waiting = await device.db.outbox.where("[entity+row]").equals(["post", id]).toArray();
  return progressOf(await device.deliveries(id), waiting);
}

export async function expectStates(device: Device, post: string, ...states: Delivery["state"][]) {
  await expectSoon(async () => {
    const deliveries = await device.deliveries(post);
    expect(deliveries.map((delivery) => delivery?.state).sort()).toEqual(states.toSorted());
  });
}

export const inAnHour = () => now() + 3600;
