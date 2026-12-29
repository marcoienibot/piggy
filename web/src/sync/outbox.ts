import {
  type Db,
  type Entity,
  emptyRow,
  getRow,
  type Media,
  type Mutation,
  type Post,
  putRow,
  type Row,
  rowsOf,
  type SaveAltText,
  type SavePost,
  type Segment,
  type Upload,
  type Waiting,
  type WireRow,
} from "./db";
import { newId } from "./ids";
import { isSame, mediaOf, uses, without } from "./segments";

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
 * Words never wait for a file. A post goes without the files that are not uploaded yet, and a change
 * at the end of the outbox adds them later.
 */
export function takeBatch(db: Db, maxCount: number): Promise<Mutation[]> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const waiting = await waitingChanges(db);
    const uploading = new Set(
      waiting.filter(({ change }) => change.type === "upload").map(({ row }) => row),
    );
    const batch: Mutation[] = [];
    let length = 0;
    for (const [index, entry] of waiting.entries()) {
      const { change } = entry;
      if (change.type === "upload" || uploading.has(entry.row)) {
        continue;
      }

      let now: Mutation = change;
      let later: Mutation | undefined;
      let heirs: [file: string, heir: Waiting][] = [];
      if (change.type === "save_post" && uses(change.segments, uploading)) {
        const isSamePost = ({ row }: Waiting) => row === entry.row;
        const next = waiting.slice(index + 1).filter(isSamePost);
        const last = waiting.slice(0, index).findLast(isSamePost)?.change;
        const isDeleted = last
          ? last.type === "delete_post"
          : (await getRow(db, "post", entry.row))?.server?.deleted_at;
        const segments = without(change.segments, uploading);
        // The next change that knows a file, because it keeps or removes it, does that instead of this one.
        // One from another tab may not know it.
        heirs = mediaOf(change.segments)
          .filter((id) => uploading.has(id))
          .flatMap((id) => {
            const heir = next.find((entry) => knows(entry, id));
            return heir ? [[id, heir]] : [];
          });
        const rest = without(change.segments, new Set(heirs.map(([id]) => id)));
        const onlyAddsFiles =
          isSame(rest, change.segments) &&
          isSame(segments, change.base) &&
          change.drop_copies.length === 0;
        if (onlyAddsFiles && !isDeleted) {
          continue;
        }
        now = { ...change, segments };
        if (uses(rest, uploading)) {
          const isSent = { alt_texts: {}, add_copies: [], drop_copies: [] };
          later = { ...change, ...isSent, id: newId(), base: segments, segments: rest };
        }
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
      for (const [id, heir] of heirs) {
        if (heir.change.type === "save_post") {
          // The server does not have the file yet, so for the server this change adds it. The changes after
          // this one start from a post that has it.
          heir.change.base = without(heir.change.base, new Set([id]));
          await db.outbox.put(heir);
        }
      }
    }
    return batch;
  });
}

function knows({ change }: Waiting, media: string) {
  return (
    change.type === "save_post" &&
    (mediaOf(change.segments).includes(media) || media in change.alt_texts)
  );
}

export function finishPush(db: Db, { results, rows }: PushAnswer): Promise<void> {
  return db.transaction("rw", [db.rows, db.outbox, db.blobs, db.failures, db.meta], async () => {
    const touched = new Map<string, Entity>();
    for (const { id, error } of results) {
      const entry = await db.outbox.get({ "change.id": id });
      // Another tab may have handled the same answer already.
      if (!entry) {
        continue;
      }
      await db.outbox.delete(entry.n);
      touched.set(entry.row, entry.entity);
      if (error !== null) {
        await db.failures.put({ id, error, change: entry.change });
      }
    }
    for (const id of await storeRows(db, rows)) {
      touched.delete(id);
    }
    for (const [id, entity] of touched) {
      await settle(db, entity, id);
    }
  });
}

const UNDO_UNTIL = "undo-until";

/** Call this before offering to undo a change that takes a file out of a post. */
export async function keepFilesOnServer(db: Db, ms: number) {
  await db.meta.put({ key: UNDO_UNTIL, value: Date.now() + ms });
}

/**
 * `idle` promises the server that nothing here can still refer to what was removed before `since`: no
 * change that waits, and none that the user can bring back with one click.
 * `seen` is the last change that the server told about. The answer to a push can be ahead of `since`.
 */
export function getPosition(db: Db): Promise<{ since: number; idle: boolean; seen: number }> {
  return db.transaction("r", db.meta, db.outbox, async () => {
    const undoUntil = (await db.meta.get(UNDO_UNTIL))?.value as number | undefined;
    const since = await getCursor(db);
    return {
      since,
      idle: (await db.outbox.count()) === 0 && Date.now() > (undoUntil ?? 0),
      seen: Math.max(since, await getSeen(db)),
    };
  });
}

/** `since` and `seen` are from before the request. Returns whether there may be more to pull. */
export function finishPull(
  db: Db,
  { since, seen = since }: { since: number; seen?: number },
  { rows, seq }: PullAnswer,
): Promise<boolean> {
  return db.transaction("rw", [db.rows, db.outbox, db.blobs, db.meta], async () => {
    if ((await getCursor(db)) !== since) {
      return true;
    }
    const startOver = rows.length === 0 && seq < seen;
    if (startOver) {
      await db.meta.delete(SEEN);
      await db.rows.toCollection().modify({ seq: 0 });
      await sendDraftsAgain(db);
    }
    await storeRows(db, rows);
    await db.meta.put({ key: "cursor", value: startOver ? 0 : seq });
    return startOver || rows.length > 0;
  });
}

/** The next file to upload, except those in `skip`. */
export function nextUpload(
  db: Db,
  skip: Set<string> = new Set(),
): Promise<{ id: string; blob: Blob | undefined } | undefined> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const next = (await waitingChanges(db)).find(
      ({ row, change }) => change.type === "upload" && !skip.has(row),
    );
    return next && { id: next.row, blob: (await db.blobs.get(next.row))?.blob };
  });
}

/** The outbox in its order, after forgetting the files that no draft needs any more. */
async function waitingChanges(db: Db): Promise<Waiting[]> {
  const waiting = await db.outbox.orderBy("n").toArray();
  const useless = waiting.filter(
    ({ row, change }) => change.type === "upload" && !isNeeded(waiting, row),
  );
  if (useless.length === 0) {
    return waiting;
  }
  for (const { row } of useless) {
    await forgetMedia(db, row);
  }
  return db.outbox.orderBy("n").toArray();
}

export function isNeeded(waiting: Waiting[], media: string) {
  const isDeleted = (post: string) =>
    waiting.findLast(({ row }) => row === post)?.change.type === "delete_post";
  return waiting.some(
    ({ row, change }) =>
      change.type === "save_post" && uses(change.segments, new Set([media])) && !isDeleted(row),
  );
}

export function finishUpload(db: Db, row: WireRow<"media">): Promise<void> {
  return db.transaction("rw", [db.rows, db.outbox, db.blobs, db.meta], async () => {
    await storeRows(db, [row]);
  });
}

/** The server will never have the file, so the posts here have to do without it. */
export function refuseUpload(db: Db, id: string, error: string): Promise<void> {
  return db.transaction("rw", [db.rows, db.outbox, db.blobs, db.failures], async () => {
    const waiting = await db.outbox.where("[entity+row]").equals(["media", id]).toArray();
    for (const { change } of waiting) {
      if (change.type === "upload") {
        await db.failures.put({ id: change.id, error, change });
      } else if (change.type === "save_alt_text" && change.text) {
        const error = "Its image was not uploaded.";
        await db.failures.put({ id: change.id, error, change });
      }
    }
    await forgetMedia(db, id);
  });
}

/**
 * The server may not have these drafts any more, or older versions of them. So it gets what it had once
 * more: it creates the drafts that are missing, and keeps a text that differs from its own as a copy.
 * What is waiting was written after that, so it is sent after that.
 */
async function sendDraftsAgain(db: Db) {
  const waiting = await db.outbox.orderBy("n").toArray();
  await db.outbox.clear();
  const images = new Set<string>();
  const sendAltTexts = async (post: string, segments: Segment[]) => {
    for (const media of mediaOf(segments).filter((id) => !images.has(id))) {
      images.add(media);
      const text = (await getRow(db, "media", media))?.server?.alt_text;
      if (text) {
        const change = { type: "save_alt_text" as const, media, post, base: "", text };
        await sendAgain(db, "media", media, change);
      }
    }
  };
  for (const row of (await rowsOf(db, "post").toArray()) as Row<"post">[]) {
    const { id: post, server } = row;
    if (!server || (server.deleted_at && !row.local)) {
      continue;
    }
    const { segments, copies } = server;
    await sendAgain(db, "post", post, {
      type: "save_post",
      post,
      base: [],
      segments,
      alt_texts: {},
      add_copies: copies,
      drop_copies: [],
    });
    await sendAltTexts(post, segments);
  }
  // As new changes, because one that was sent can get other files now.
  for (const { entity, row, change } of waiting) {
    await db.outbox.add({ entity, row, change: { ...change, id: newId() }, sent: false });
    if (change.type === "save_post") {
      // It can bring back an image that the server had no post for.
      await sendAltTexts(change.post, change.segments);
    }
  }
  // The next pull drops the uploads of the files that the server still has.
  for (const row of (await rowsOf(db, "media").toArray()) as Row<"media">[]) {
    const file = await db.blobs.get(row.id);
    if (row.server && file) {
      await sendAgain(db, "media", row.id, { type: "upload", name: file.name ?? "image" });
      await putRow(db, { ...row, server: null, local: row.local ?? row.server });
    }
  }
}

async function sendAgain(
  db: Db,
  entity: Entity,
  id: string,
  change: SavePost | SaveAltText | Upload,
) {
  await db.outbox.add({ entity, row: id, change: { id: newId(), ...change }, sent: false });
  const row = await db.rows.get([entity, id]);
  if (row && !row.local) {
    await putRow(db, { ...row, local: row.server });
  }
}

async function getCursor(db: Db) {
  return ((await db.meta.get("cursor"))?.value as number | undefined) ?? 0;
}

const SEEN = "seen";

async function getSeen(db: Db) {
  return ((await db.meta.get(SEEN))?.value as number | undefined) ?? 0;
}

function uploadsOf(db: Db, media: string) {
  return db.outbox
    .where("[entity+row]")
    .equals(["media", media])
    .filter(({ change }) => change.type === "upload");
}

/** Drops a file that is not on the server, and takes it out of every post here. */
async function forgetMedia(db: Db, id: string) {
  await db.outbox.where("[entity+row]").equals(["media", id]).delete();
  await settle(db, "media", id);

  const media = new Set([id]);
  for (const entry of await db.outbox.toArray()) {
    const { change } = entry;
    if (
      change.type !== "save_post" ||
      entry.sent ||
      !uses([...change.base, ...change.segments], media)
    ) {
      continue;
    }
    change.base = without(change.base, media);
    change.segments = without(change.segments, media);
    await db.outbox.put(entry);
    const row = await db.rows.get(["post", entry.row]);
    if (row?.local) {
      const local = row.local as Post;
      row.local = { ...local, segments: without(local.segments, media) };
      await putRow(db, row);
    }
  }
}

/** The server has the file, so it does not need it from here. */
async function dropFile(db: Db, id: string, { mime }: Media) {
  await uploadsOf(db, id).delete();
  if (mime.startsWith("video/")) {
    // Too big to keep twice. From now on it plays from the server.
    await db.blobs.delete(id);
  }
}

/** Returns the ids of the rows that were older here. */
async function storeRows(db: Db, rows: WireRow[]): Promise<string[]> {
  const stored: string[] = [];
  const seen = Math.max(await getSeen(db), ...rows.map(({ seq }) => seq));
  await db.meta.put({ key: SEEN, value: seen });
  for (const { entity, id, seq, data } of rows) {
    const row = (await db.rows.get([entity, id])) ?? emptyRow(entity, id);
    // The answer to a push and the next pull bring the same row twice.
    if (seq > row.seq || (seq === row.seq && row.local)) {
      if (entity === "media" && data) {
        await dropFile(db, id, data as Media);
      }
      await settleRow(db, { ...row, seq, server: data });
      stored.push(id);
    }
  }
  return stored;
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
