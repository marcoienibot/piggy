import {
  type Db,
  type Entity,
  emptyRow,
  type Mutation,
  type Post,
  putRow,
  type Row,
  type Segment,
  type Waiting,
  type WireRow,
} from "./db";
import { newId } from "./ids";
import { isSame } from "./mutations";

/**
 * What the engine reads from and writes to IndexedDB. Each function is one transaction, so that a
 * crash, another tab or a keystroke can never come in between.
 */

export interface PushAnswer {
  results: { id: string; error: string | null }[];
  rows: WireRow[];
}

export interface PullAnswer {
  rows: WireRow[];
  seq: number;
}

/** Some reverse proxies refuse requests of more than 1 MB. */
const MAX_BATCH_LENGTH = 500_000;

/**
 * Picks the changes to send now and marks them as sent: from here on the server may have them.
 * Words never wait for a file. The post goes without it, and a second change adds it later.
 */
export function takeBatch(db: Db, maxCount: number): Promise<Mutation[]> {
  return db.transaction("rw", db.outbox, async () => {
    const waiting = await db.outbox.orderBy("n").toArray();
    const uploading = new Set(
      waiting.filter(({ change }) => change.type === "upload").map(({ row }) => row),
    );
    const held = new Set<string>();
    const batch: Mutation[] = [];
    let length = 0;
    for (const [index, entry] of waiting.entries()) {
      const { change } = entry;
      if (held.has(entry.row)) {
        continue;
      }
      if (change.type === "upload") {
        held.add(entry.row);
        continue;
      }

      let now: Mutation = change;
      let later: Mutation | undefined;
      if (change.type === "save_post" && uses(change.segments, uploading)) {
        const segments = without(change.segments, uploading);
        const isLast = !waiting.slice(index + 1).some(({ row }) => row === entry.row);
        if (!isLast || (isSame(segments, change.base) && change.drop_copies.length === 0)) {
          held.add(entry.row);
          continue;
        }
        now = { ...change, segments };
        later = { ...change, id: newId(), base: segments, drop_copies: [] };
      }

      length += JSON.stringify(now).length;
      if (batch.length > 0 && (batch.length === maxCount || length > MAX_BATCH_LENGTH)) {
        break;
      }
      batch.push(now);
      if (!entry.sent) {
        await db.outbox.put({ ...entry, change: now, sent: true });
      }
      if (later) {
        await db.outbox.add({ entity: entry.entity, row: entry.row, change: later, sent: false });
      }
    }
    return batch;
  });
}

export function finishPush(db: Db, { results, rows }: PushAnswer): Promise<void> {
  return db.transaction("rw", [db.rows, db.outbox, db.blobs, db.failures], async () => {
    const touched: [Entity, string][] = [];
    for (const { id, error } of results) {
      const entry = await db.outbox.get({ "change.id": id });
      // Another tab may have handled the same answer already.
      if (!entry) {
        continue;
      }
      await db.outbox.delete(entry.n);
      touched.push([entry.entity, entry.row]);
      if (error !== null) {
        await db.failures.put({ id, error, change: entry.change });
      }
    }
    await storeRows(db, rows);
    for (const [entity, id] of touched) {
      await settle(db, entity, id);
    }
  });
}

/** `idle` promises the server that no change from before `since` is still waiting here. */
export function getPosition(db: Db): Promise<{ since: number; idle: boolean }> {
  return db.transaction("r", db.meta, db.outbox, async () => ({
    since: await getCursor(db),
    idle: (await db.outbox.count()) === 0,
  }));
}

/** Returns whether there may be more to pull. */
export function finishPull(db: Db, since: number, { rows, seq }: PullAnswer): Promise<boolean> {
  return db.transaction("rw", [db.rows, db.outbox, db.blobs, db.meta], async () => {
    if ((await getCursor(db)) !== since) {
      return true;
    }
    const startOver = rows.length === 0 && seq < since;
    if (startOver) {
      await db.rows.toCollection().modify({ seq: 0 });
    }
    await storeRows(db, rows);
    await db.meta.put({ key: "cursor", value: startOver ? 0 : seq });
    return startOver || rows.length > 0;
  });
}

/** The next file to upload. Forgets files that were removed from their post in the meantime. */
export function nextUpload(db: Db): Promise<{ id: string; blob: Blob | undefined } | undefined> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const waiting = await db.outbox.orderBy("n").toArray();
    for (const { row: id, change } of waiting) {
      if (change.type !== "upload") {
        continue;
      }
      if (isNeeded(waiting, id)) {
        return { id, blob: (await db.blobs.get(id))?.blob };
      }
      await forgetMedia(db, id);
    }
  });
}

export function isNeeded(waiting: Waiting[], media: string) {
  return waiting.some(
    ({ change }) => change.type === "save_post" && uses(change.segments, new Set([media])),
  );
}

export function finishUpload(db: Db, row: WireRow<"media">): Promise<void> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    await uploadsOf(db, row.id).delete();
    await storeRows(db, [row]);
    if (row.data?.mime.startsWith("video/")) {
      // Too big to keep twice. From now on it plays from the server.
      await db.blobs.delete(row.id);
    }
  });
}

/** Takes the file out of every post here, since the server will never have it. */
export function refuseUpload(db: Db, id: string, error: string): Promise<void> {
  return db.transaction("rw", [db.rows, db.outbox, db.blobs, db.failures], async () => {
    const upload = await uploadsOf(db, id).first();
    if (!upload) {
      return;
    }
    await db.failures.put({ id: upload.change.id, error, change: upload.change });
    await forgetMedia(db, id);

    const media = new Set([id]);
    const posts = new Set<string>();
    for (const entry of await db.outbox.toArray()) {
      if (entry.change.type === "save_post" && !entry.sent) {
        entry.change.base = without(entry.change.base, media);
        entry.change.segments = without(entry.change.segments, media);
        await db.outbox.put(entry);
        posts.add(entry.row);
      }
    }
    for (const post of posts) {
      const row = await db.rows.get(["post", post]);
      const local = row?.local as Post | undefined;
      if (row && local && uses(local.segments, media)) {
        row.local = { ...local, segments: without(local.segments, media) };
        await putRow(db, row);
      }
    }
  });
}

async function getCursor(db: Db) {
  return ((await db.meta.get("cursor"))?.value as number | undefined) ?? 0;
}

function uploadsOf(db: Db, media: string) {
  return db.outbox
    .where("[entity+row]")
    .equals(["media", media])
    .filter(({ change }) => change.type === "upload");
}

async function forgetMedia(db: Db, id: string) {
  await db.outbox.where("[entity+row]").equals(["media", id]).delete();
  await settle(db, "media", id);
}

async function storeRows(db: Db, rows: WireRow[]) {
  for (const { entity, id, seq, data } of rows) {
    const row = (await db.rows.get([entity, id])) ?? emptyRow(entity, id);
    // The answer to a push and the next pull bring the same row twice.
    if (seq > row.seq || (seq === row.seq && row.local)) {
      await settleRow(db, { ...row, seq, server: data });
    }
  }
}

async function settle(db: Db, entity: Entity, id: string) {
  const row = await db.rows.get([entity, id]);
  if (row) {
    await settleRow(db, row);
  }
}

/** Stores a row, and shows the server's version unless changes of the row are still waiting. */
async function settleRow(db: Db, row: Row) {
  const { entity, id } = row;
  const waiting = await db.outbox.where("[entity+row]").equals([entity, id]).count();
  if (waiting === 0) {
    row.local = null;
  }
  if (row.server || row.local) {
    await putRow(db, row);
    return;
  }
  await db.rows.delete([entity, id]);
  if (entity === "media") {
    await db.blobs.delete(id);
  }
}

function uses(segments: Segment[], media: Set<string>) {
  return segments.some((segment) => segment.media_ids.some((id) => media.has(id)));
}

function without(segments: Segment[], media: Set<string>): Segment[] {
  return segments.map((segment) => ({
    ...segment,
    media_ids: segment.media_ids.filter((id) => !media.has(id)),
  }));
}
