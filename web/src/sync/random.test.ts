// @vitest-environment node
import { expect, test } from "vitest";
import { storedImage } from "../testing";
import { Db, getRow, type Mutation, type Post, type Segment, view, type WireRow } from "./db";
import { newId } from "./ids";
import { publish, savePerson, savePost, saveVariant } from "./mutations";
import { finishPush, finishUpload, nextUpload, takeBatch } from "./outbox";
import { mediaOf } from "./segments";

const RUNS = 100;
const STEPS = 25;
const [POST, OWN, SHARED, ALICE] = [newId(), newId(), newId(), newId()];

test("any order of writing, publishing, uploads and lost answers ends well", async () => {
  for (let seed = 1; seed <= RUNS; seed++) {
    const db = new Db(newId(), () => {});
    try {
      await run(db, seed);
    } catch (error) {
      throw new Error(`It fails with the seed ${seed}: ${error}`, { cause: error });
    } finally {
      await db.delete();
    }
  }
}, 30_000);

async function run(db: Db, seed: number) {
  const random = randomFrom(seed);
  const server = new FakeServer();
  let asked = 0;
  let handle = "";

  async function tag() {
    handle = `@${random(1000)}`;
    await savePerson(db, ALICE, { texts: { x: handle } });
  }

  async function write() {
    const post = view(await getRow(db, "post", POST));
    const isOwn = random(2) === 0;
    const from = isOwn ? (post?.variants[OWN]?.segments ?? null) : (post?.segments ?? []);
    const [before] = from ?? [];
    const segment = before ?? { id: newId(), text: "", media_ids: [] };
    const media_ids = segment.media_ids.filter(() => random(4) > 0);
    if (random(2) === 0) {
      const id = newId();
      await db.blobs.put({ id, blob: new Blob(["bytes"], { type: "image/png" }) });
      media_ids.push(id);
    }
    const to = [{ ...segment, text: `${segment.text}${random(10)}`, media_ids }];
    await (isOwn ? saveVariant(db, POST, OWN, from, to) : savePost(db, POST, from ?? [], to));
  }

  async function ask() {
    const post = view(await getRow(db, "post", POST));
    const channel = random(2) === 0 ? OWN : SHARED;
    const segments = textFor(post, channel).map(({ media_ids, ...segment }) => ({
      ...segment,
      media: media_ids.map((id) => ({ id, alt_text: "" })),
    }));
    const before = await db.outbox.count();
    await publish(db, POST, {
      at: null,
      deliveries: [{ channel, segments, settings: { handle }, reminder: false }],
    });
    asked += (await db.outbox.count()) - before;
  }

  async function push(maxCount: number, isAnswerLost: boolean) {
    const batch = await takeBatch(db, maxCount);
    const rows = server.push(batch);
    if (!isAnswerLost) {
      await finishPush(db, { results: batch.map(({ id }) => ({ id, error: null })), rows });
    }
  }

  async function upload() {
    const next = await nextUpload(db);
    if (next) {
      await finishUpload(db, server.upload(next.id));
    }
  }

  const steps = [write, write, tag, ask, upload, () => push(1 + random(4), random(3) === 0)];
  for (let step = 0; step < STEPS; step++) {
    await steps[random(steps.length)]?.();
  }
  const last = view(await getRow(db, "post", POST));
  for (let step = 0; (await db.outbox.count()) > 0; step++) {
    expect(step, "everything is sent at some point").toBeLessThan(STEPS * 3);
    await upload();
    await push(100, false);
  }
  expect(textFor(server.post, SHARED)).toEqual(textFor(last, SHARED));
  expect(textFor(server.post, OWN)).toEqual(textFor(last, OWN));
  expect(server.published).toBe(asked);
}

function textFor(post: Post | null, channel: string): Segment[] {
  return post?.variants[channel]?.segments ?? post?.segments ?? [];
}

/** Always the same numbers for a seed, so that a run that failed can be repeated. */
function randomFrom(seed: number) {
  let state = seed;
  return (below: number) => {
    state = (state * 48_271) % 2_147_483_647;
    return state % below;
  };
}

/** What a server does for a single browser. It fails if it is asked for something that makes no sense. */
class FakeServer {
  readonly post: Post = {
    segments: [],
    copies: [],
    deleted_at: null,
    channels: [OWN, SHARED],
    variants: {},
  };
  published = 0;
  #handle = "";
  readonly #files = new Set<string>();
  readonly #known = new Set<string>();
  #seq = 0;

  push(batch: Mutation[]): WireRow[] {
    for (const change of batch.filter(({ id }) => !this.#known.has(id))) {
      this.#known.add(change.id);
      this.#apply(change);
    }
    return [{ entity: "post", id: POST, seq: ++this.#seq, data: structuredClone(this.post) }];
  }

  upload(id: string): WireRow<"media"> {
    this.#files.add(id);
    return { entity: "media", id, seq: ++this.#seq, data: storedImage() };
  }

  #apply(change: Mutation) {
    if (change.type === "publish") {
      for (const { channel, segments, settings } of change.deliveries) {
        expect(settings.handle, "the address book").toBe(this.#handle);
        const texts = segments.map(({ id, text, media }) => ({
          id,
          text,
          media_ids: media.map(({ id }) => id),
        }));
        expect(texts, "what is published").toEqual(textFor(this.post, channel));
        this.published++;
      }
    } else if (change.type === "save_person") {
      this.#handle = change.texts?.x ?? "";
    } else if (change.type === "save_post") {
      this.#expectKnown(change.segments);
      expect(change.base, "the base of a text").toEqual(this.post.segments);
      this.post.segments = change.segments;
    } else if (change.type === "save_variant") {
      this.#expectKnown(change.segments);
      const { segments = null } = this.post.variants[change.channel] ?? {};
      expect(change.base, "the base of an own text").toEqual(segments);
      this.post.variants[change.channel] = {
        segments: change.segments,
        settings: {},
        reminder: null,
      };
    }
  }

  #expectKnown(segments: Segment[] | null) {
    const unknown = mediaOf(segments).filter((id) => !this.#files.has(id));
    expect(unknown, "files that were not uploaded").toEqual([]);
  }
}
