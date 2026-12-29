import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { readEvents } from "../src/api";
import { AI_SETTINGS, getRow, view } from "../src/sync/db";
import { newId } from "../src/sync/ids";
import { saveAiAction, saveAiSettings, saveAltText, savePost } from "../src/sync/mutations";
import { Device, expectSoon, TestServer } from "./harness";

let server: TestServer;
const devices: Device[] = [];

beforeEach(async () => {
  server = await TestServer.start();
});

afterEach(async () => {
  for (const device of devices.splice(0)) {
    device.stop();
    await device.db.delete();
  }
  await server.stop();
});

async function device() {
  const device = await Device.signedIn(server);
  devices.push(device);
  return device;
}

const HELLO = JSON.stringify({
  type: "control_response",
  response: {
    response: {
      account: { apiProvider: "firstParty", subscriptionType: "Plan" },
      models: [{ value: "sonnet", resolvedModel: "claude-sonnet", displayName: "Sonnet" }],
    },
  },
});
const READY = JSON.stringify({
  type: "system",
  subtype: "init",
  tools: ["StructuredOutput"],
  mcp_servers: [],
  apiKeySource: "none",
});

/** A `claude` that says hello, and does what `answer` says when it is asked something. */
const claude = (answer: string) =>
  `read -r hello; echo '${HELLO}'; read -r prompt || exit 0; echo run >>"$0.runs"; ${answer}`;

const says = (text: string) => {
  const result = JSON.stringify({ type: "result", structured_output: { text } });
  return `echo '${READY}'; echo '${result}'`;
};

function edit(device: Device, post: string, signal = new AbortController().signal) {
  const states: string[] = [];
  const body = { instruction: "Fix it", post };
  const run = readEvents(
    "POST",
    "/api/ai/edit",
    { body, signal, timeout: 30_000, fetch: device.fetch },
    (data) => states.push(JSON.parse(data).state),
  );
  return { states, run };
}

function isRunning(pid: string) {
  try {
    process.kill(Number(pid), 0);
    return true;
  } catch {
    return false;
  }
}

test("an edit arrives while the connection is open, and closing it stops the program", async () => {
  // The helper outlives the program that started it.
  await server.install("claude", claude(`sleep 60 & echo $! >"$0.helper"; wait`));
  const phone = await device();
  const cancel = new AbortController();
  const first = edit(phone, "Helo", cancel.signal);
  await expectSoon(() => expect(first.states).toEqual(["running"]));
  const second = edit(phone, "Helo");
  second.run.catch(() => {});
  await expectSoon(() => expect(second.states).toEqual(["queued"]));

  const helper = await vi.waitFor(async () => {
    const pid = await server.left("claude.helper");
    expect(pid).toMatch(/\d\n/);
    return pid;
  }, 5_000);
  expect(isRunning(helper)).toBe(true);
  cancel.abort();
  await expect(first.run).rejects.toThrow();
  await expectSoon(() => expect(isRunning(helper)).toBe(false));

  // The other run gets its turn, and ends with the server.
  const next = await vi.waitFor(async () => {
    const pid = await server.left("claude.helper");
    expect(pid).toMatch(/\d\n/);
    expect(pid).not.toBe(helper);
    return pid;
  }, 5_000);
  await server.kill();
  await expectSoon(() => expect(isRunning(next)).toBe(false));
});

const PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
  "base64",
);

/** A new post with an image, like the composer makes it. */
async function attach({ db }: Device) {
  const [post, segment, media] = [newId(), newId(), newId()];
  await db.blobs.put({ id: media, blob: new Blob([PNG], { type: "image/png" }), name: "a.png" });
  await savePost(db, post, [], [{ id: segment, text: "Look", media_ids: [media] }]);
  return { post, media };
}

const image = async ({ db }: Device, media: string) => view(await getRow(db, "media", media));

test.each([
  ["runs", (phone: Device) => edit(phone, "Helo").run],
  ["says who is signed in", (phone: Device) => phone.fetch("/api/ai")],
])("a program that %s gets the time to stop when the server does", async (_, start) => {
  // It could be renewing its sign-in.
  const slow = `trap 'sleep 0.3; echo saved >"$0.saved"; exit' TERM; echo >"$0.ready"; while :; do sleep 0.1; done`;
  await server.install("claude", slow);
  start(await device()).catch(() => {});
  await expectSoon(async () => {
    await server.left("claude.ready");
  });
  await server.kill();
  expect(await server.left("claude.saved")).toBe("saved\n");
});

test("a text that was written offline wins against the AI, without a copy", async () => {
  await server.install("claude", claude(says("A cat.")));
  const [phone, laptop] = [await device(), await device()];
  // The user wrote this one before the image was sent.
  phone.goOffline();
  const own = await attach(phone);
  await saveAltText(phone.db, own.media, own.post, "", "Tom");
  phone.goOnline();
  const { post, media } = await attach(phone);
  await expectSoon(async () =>
    expect(await image(laptop, media)).toMatchObject({ alt_source: "pending" }),
  );

  laptop.goOffline();
  await vi.waitFor(
    async () =>
      expect(await image(phone, media)).toMatchObject({ alt_text: "A cat.", alt_source: "ai" }),
    15_000,
  );
  expect(await image(phone, own.media)).toMatchObject({ alt_text: "Tom", alt_source: "user" });
  expect(await server.left("claude.runs")).toBe("run\n");

  await saveAltText(laptop.db, media, post, "", "Tim");
  laptop.goOnline();
  await expectSoon(async () =>
    expect(await image(phone, media)).toMatchObject({ alt_text: "Tim", alt_source: "user" }),
  );
  expect((await phone.post(post))?.copies).toEqual([]);
});

test("the AI settings and texts come back after a backup was restored", async () => {
  await server.install("claude", claude(says("A cat.")));
  const phone = await device();
  const action = newId();
  await phone.write(newId(), "Before the backup");
  await phone.sent();
  server.backUp();

  await saveAiAction(phone.db, action, { label: "Shout", prompt: "Louder", position: 5 });
  await saveAiSettings(phone.db, { model: "claude/sonnet" });
  const { media } = await attach(phone);
  await vi.waitFor(
    async () => expect(await image(phone, media)).toMatchObject({ alt_source: "ai" }),
    15_000,
  );
  await server.restoreBackup();
  phone.goOnline();

  const laptop = await device();
  await vi.waitFor(async () => {
    expect(await image(laptop, media)).toMatchObject({ alt_text: "A cat.", alt_source: "ai" });
    const row = async (entity: "ai_action" | "ai_settings", id: string) =>
      view(await getRow(laptop.db, entity, id));
    expect(await row("ai_action", action)).toMatchObject({ label: "Shout", position: 5 });
    expect(await row("ai_settings", AI_SETTINGS)).toEqual({ model: "claude/sonnet" });
  }, 15_000);
  // Nobody had to ask the AI again.
  expect(await server.left("claude.runs")).toBe("run\n");
}, 30_000);
