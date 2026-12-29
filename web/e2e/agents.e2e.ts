import { afterEach, beforeEach, expect, test } from "vitest";
import { newId } from "../src/sync/ids";
import { type Device, expectSoon, TestServer } from "./harness";
import { channel, publishAll, World } from "./world";

const VERSION = "2026-07-28";

/** An AI agent that speaks the latest version of MCP. */
class Agent {
  readonly #server: TestServer;
  readonly #token: string;

  private constructor(server: TestServer, token: string) {
    this.#server = server;
    this.#token = token;
  }

  static async with(server: TestServer, device: Device, name: string) {
    const { secret } = await device.call("POST", "/api/tokens", { name });
    return new Agent(server, secret);
  }

  async call(name: string, args: object = {}) {
    const prefix = "io.modelcontextprotocol";
    const _meta = {
      [`${prefix}/protocolVersion`]: VERSION,
      [`${prefix}/clientInfo`]: { name: "e2e", version: "1" },
      [`${prefix}/clientCapabilities`]: {},
    };
    const params = { name, arguments: args, _meta };
    const response = await fetch(`${this.#server.origin}/mcp`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${this.#token}`,
        "Content-Type": "application/json",
        Accept: "application/json, text/event-stream",
        "MCP-Protocol-Version": VERSION,
        "Mcp-Method": "tools/call",
        "Mcp-Name": name,
      },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params }),
    });
    const { result } = await response.json();
    const text = result.content[0].text;
    if (result.isError) {
      throw new Error(text);
    }
    return JSON.parse(text);
  }
}

let world: World;
beforeEach(async () => {
  world = await World.start();
});
afterEach(() => world.stop());

test("an agent writes a draft, the user changes it, and only the user publishes it", async () => {
  const [laptop, phone] = [await world.connected(), await world.device()];
  const agent = await Agent.with(world.server, laptop, "Writer");
  const bluesky = await channel(laptop, "buffer", "bluesky");
  const draft = await agent.call("create_draft", {
    posts: [{ text: "Fresh bread every morning" }],
    channels: [{ id: bluesky.id }],
  });
  await expectSoon(async () =>
    expect(await phone.post(draft.id)).toMatchObject({ origin: "Writer", channels: [bluesky.id] }),
  );

  // Both change it at the same time.
  await phone.write(draft.id, "Fresh rolls every morning");
  await phone.sent();
  const [first] = draft.posts;
  const posts = [{ id: first.id, text: "Fresh bread every day" }];
  const change = { draft: draft.id, version: draft.version, posts };
  const merged = await agent.call("update_draft", change);
  expect(merged.posts[0].text).toBe("Fresh rolls every day");
  expect(merged.channels[0].problems).toEqual([]);
  await expectSoon(async () =>
    expect(await phone.texts(draft.id)).toEqual(["Fresh rolls every day"]),
  );

  // An image, the way that the tool describes.
  const { url } = await agent.call("attach_file", { draft: draft.id, alt_text: "Rolls" });
  const image = Buffer.from("R0lGODlhAQABAAAAACwAAAAAAQABAAA=", "base64");
  const answer = await fetch(url, { method: "PUT", body: image });
  expect(answer.status).toBe(200);
  await expectSoon(async () => {
    const post = await phone.post(draft.id);
    expect(post?.segments[0]?.media_ids).toHaveLength(1);
  });

  await publishAll(phone, draft.id, null, [bluesky]);
  await phone.sent();
  const late = { ...change, version: merged.version };
  await expect(agent.call("update_draft", late)).rejects.toThrow(/agents cannot change it/);
  await expectSoon(() =>
    expect(world.buffer.posts.map(({ input }) => input.text)).toEqual(["Fresh rolls every day"]),
  );
});

test("a draft still says that an agent worked on it after a backup was restored", async () => {
  const device = await world.device();
  const agent = await Agent.with(world.server, device, "Writer");
  const mine = newId();
  await device.write(mine, "Written before");
  await device.sent();
  world.server.backUp();
  const { version, posts: before } = await agent.call("read_draft", { draft: mine });
  const posts = [{ id: before[0].id, text: before[0].text }, { text: "Added later" }];
  await agent.call("update_draft", { draft: mine, version, posts });
  const { id } = await agent.call("create_draft", { posts: [{ text: "Written later" }] });
  await expectSoon(async () => {
    expect(await device.texts(mine)).toEqual(["Written before", "Added later"]);
    expect(await device.texts(id)).toEqual(["Written later"]);
  });
  await world.server.restoreBackup();
  device.engine?.reconnect();
  // The token is in the backup, and the draft comes back from the browser.
  await expectSoon(async () => {
    const changed = await agent.call("read_draft", { draft: mine });
    expect(changed).toMatchObject({ agent: "Writer", posts });
    const created = await agent.call("read_draft", { draft: id });
    expect(created).toMatchObject({ agent: "Writer", posts: [{ text: "Written later" }] });
  });
});

test("agents leave nothing behind in the memory", { timeout: 60_000 }, async () => {
  const idle = await TestServer.start();
  const start = idle.memory();
  await idle.stop();

  const device = await world.connected();
  const before = world.server.memory();
  for (let round = 0; round < 10; round += 1) {
    const agent = await Agent.with(world.server, device, `Agent ${round}`);
    for (let n = 0; n < 10; n += 1) {
      const { id } = await agent.call("create_draft", { posts: [{ text: "Hi ".repeat(1000) }] });
      await agent.call("read_draft", { draft: id });
      await agent.call("list_channels");
    }
  }
  const after = world.server.memory();
  const [a, b, c] = [start, before, after].map((megabytes) => `${megabytes.toFixed(1)} MB`);
  console.log(
    `Memory of the server: ${a} after signing in, ${b} with a browser, ${c} after agents`,
  );
  expect(after - before).toBeLessThan(10);
});
