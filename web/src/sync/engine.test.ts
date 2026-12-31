// @vitest-environment node
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { Db, getRow, type Mutation } from "./db";
import { Engine } from "./engine";
import { newId } from "./ids";
import { deletePost, savePost } from "./mutations";

let db: Db;
let stop: AbortController;
const onTrouble = vi.fn();

beforeEach(() => {
  db = new Db(newId(), () => {});
  stop = new AbortController();
  onTrouble.mockReset();
});
afterEach(async () => {
  stop.abort();
  await db.delete();
});

const refusal = (status: number, error: string) => Response.json({ error }, { status });

/** Runs the engine against a server that has no events and nothing to pull. */
function run(
  push: (mutations: Mutation[]) => Response | Promise<Response>,
  pull: () => object | Promise<object> = () => ({ rows: [], seq: 0 }),
  upload: (id: string, signal: AbortSignal) => Response | Promise<Response> = () =>
    refusal(500, ""),
) {
  const fetch = async (path: RequestInfo | URL, init?: RequestInit) => {
    const [, media] = String(path).split("/api/media/");
    if (media && init?.signal) {
      return upload(media, init.signal);
    }
    switch (String(path).split("?")[0]) {
      case "/api/sync/push":
        return push(JSON.parse(String(init?.body)).mutations);
      case "/api/sync/pull":
        return Response.json(await pull());
      default:
        return new Promise<Response>((_, reject) => {
          init?.signal?.addEventListener("abort", () => reject(init.signal?.reason));
        });
    }
  };
  const engine = new Engine({ db, fetch, onTrouble, delay: 0 });
  engine.run(stop.signal);
  return engine;
}

const accept = (mutations: Mutation[]) =>
  Response.json({ results: mutations.map(({ id }) => ({ id, error: null })), rows: [] });

const write = (post: string, text: string) =>
  savePost(db, post, [], [{ id: newId(), text, media_ids: [] }]);

const isDone = () => vi.waitFor(async () => expect(await db.outbox.count()).toBe(0));

test("one change that the server cannot take does not block the others", async () => {
  const [good, bad, alsoGood] = [newId(), newId(), newId()];
  for (const post of [good, bad, alsoGood]) {
    await write(post, "text");
  }
  const accepted: string[] = [];
  run((mutations) => {
    const posts = mutations.map((mutation) => ("post" in mutation ? mutation.post : ""));
    if (posts.includes(bad)) {
      return refusal(422, "This makes no sense.");
    }
    accepted.push(...posts);
    return accept(mutations);
  });
  await isDone();
  expect(accepted).toEqual([good, alsoGood]);
  expect(await db.failures.toArray()).toMatchObject([
    { error: "This makes no sense.", change: { post: bad } },
  ]);
});

test("half of an emoji does not keep the server from reading the rest", async () => {
  await write(newId(), "Nice quote \ud83d…");
  let sent = "";
  run((mutations) => {
    sent = JSON.stringify(mutations);
    return accept(mutations);
  });
  await isDone();
  // Not as an escape, which JSON allows and the server does not.
  expect(sent).toContain("Nice quote \ufffd…");
});

test.each([
  ["a server error", () => refusal(500, "Something went wrong."), "Something went wrong."],
  ["an ended session", () => refusal(401, "Sign in first."), "Sign in first."],
  ["a proxy page", () => new Response("<h1>Bad gateway</h1>", { status: 502 }), /^Cannot reach/],
  ["an answer without results", () => Response.json({}), /^Cannot reach/],
])("with %s, changes wait and the reason is known", async (_, answer, reason) => {
  const post = newId();
  await write(post, "text");
  let isBroken = true;
  const engine = run((mutations) => (isBroken ? answer() : accept(mutations)));
  await vi.waitFor(() => expect(onTrouble).toHaveBeenCalled());
  expect((await db.meta.get("trouble:exchange"))?.value).toMatch(reason);
  expect(await db.outbox.count()).toBe(1);
  expect(await db.failures.count()).toBe(0);

  isBroken = false;
  onTrouble.mockClear();
  engine.reconnect();
  await isDone();
  await vi.waitFor(async () => expect(await db.meta.get("trouble:exchange")).toBeUndefined());
  // So that the app does not say that it is offline any longer.
  await vi.waitFor(() => expect(onTrouble).toHaveBeenCalledOnce());
});

test("writing does not cause more attempts while the server has trouble", async () => {
  const post = newId();
  await write(post, "a");
  const push = vi.fn(() => refusal(500, "Something went wrong."));
  run(push);
  await vi.waitFor(() => expect(onTrouble).toHaveBeenCalled());
  for (const text of ["b", "c", "d"]) {
    await write(post, text);
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  expect(push).toHaveBeenCalledOnce();
});

test("a reconnect during an attempt that fails leads to a new one at once", async () => {
  await write(newId(), "text");
  let fail = () => {};
  const failure = new Promise<Response>((resolve) => {
    fail = () => resolve(refusal(500, "Something went wrong."));
  });
  let attempts = 0;
  const engine = run((mutations) => (attempts++ === 0 ? failure : accept(mutations)));
  await vi.waitFor(() => expect(attempts).toBe(1));
  engine.reconnect();
  fail();
  await isDone();
});

/** A post with a file that waits for its upload. */
async function writeWithFile() {
  const [post, media] = [newId(), newId()];
  await db.blobs.put({ id: media, blob: new Blob(["bytes"], { type: "image/png" }) });
  const segments = [{ id: newId(), text: "Look", media_ids: [media] }];
  await savePost(db, post, [], segments);
  return { post, media, segments };
}

test("a file that does not get through does not stop the next one", async () => {
  const [first, second] = [await writeWithFile(), await writeWithFile()];
  const uploads: string[] = [];
  const pull = () => ({ rows: [], seq: 1 });
  run(accept, pull, (id) => {
    uploads.push(id);
    const data = { mime: "image/png", size: 5, width: 1, height: 1, alt_text: "" };
    return id === first.media
      ? refusal(500, "Something went wrong.")
      : Response.json({ entity: "media", id, seq: 1, data });
  });
  await vi.waitFor(async () =>
    expect((await db.meta.get("trouble:upload"))?.value).toBe("Something went wrong."),
  );
  expect(uploads).toEqual([first.media, second.media]);
  expect((await getRow(db, "media", second.media))?.server).toBeTruthy();
});

test("files wait for the first pull, which shows if the server lost changes", async () => {
  const media = newId();
  await db.blobs.put({ id: media, blob: new Blob(["bytes"], { type: "image/png" }) });
  await savePost(db, newId(), [], [{ id: newId(), text: "", media_ids: [media] }]);
  let answer = (_: object) => {};
  const upload = vi.fn(() => refusal(415, "Not an image."));
  run(accept, () => new Promise((resolve) => (answer = resolve)), upload);
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(upload).not.toHaveBeenCalled();
  answer({ rows: [], seq: 0 });
  await vi.waitFor(() => expect(upload).toHaveBeenCalled());
});

test("deleting a draft stops the upload of its file", async () => {
  const { post, media, segments } = await writeWithFile();
  let uploading: AbortSignal | undefined;
  run(accept, undefined, (_, signal) => {
    uploading = signal;
    return new Promise((_, reject) => {
      signal.addEventListener("abort", () => reject(signal.reason));
    });
  });
  await vi.waitFor(() => expect(uploading).toBeDefined());
  await deletePost(db, post, { segments, copies: [] });
  await isDone();
  expect(uploading?.aborted).toBe(true);
  expect(await getRow(db, "media", media)).toBeUndefined();
  expect(await db.failures.count()).toBe(0);
});

test("an answer that arrives after the stop is ignored", async () => {
  const post = newId();
  const row = {
    entity: "post",
    id: post,
    seq: 1,
    data: { segments: [], copies: [], deleted_at: null },
  };
  run(accept, () => {
    stop.abort();
    return { rows: [row] as never[], seq: 1 };
  });
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(await getRow(db, "post", post)).toBeUndefined();
});
