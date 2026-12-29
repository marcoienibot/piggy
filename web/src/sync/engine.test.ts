// @vitest-environment node
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { Db, getRow, type Mutation } from "./db";
import { Engine } from "./engine";
import { newId } from "./ids";
import { savePost } from "./mutations";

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
function run(push: (mutations: Mutation[]) => Response, pull = () => ({ rows: [], seq: 0 })) {
  const fetch = async (path: RequestInfo | URL, init?: RequestInit) => {
    switch (String(path).split("?")[0]) {
      case "/api/sync/push":
        return push(JSON.parse(String(init?.body)).mutations);
      case "/api/sync/pull":
        return Response.json(pull());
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
    const posts = mutations.map((mutation) => mutation.post);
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
  engine.reconnect();
  await isDone();
  await vi.waitFor(async () => expect(await db.meta.get("trouble:exchange")).toBeUndefined());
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
