import {
  type Db,
  type Entities,
  type Entity,
  emptyRow,
  getRow,
  type Media,
  putRow,
  type Segment,
  view,
  type Waiting,
} from "./db";
import { newId } from "./ids";

/**
 * Every change the user makes goes through one of these functions. Each stores the change where the
 * page reads it and queues it for the server, in one transaction. They return the new version of the row.
 */

/**
 * `from` is what the editor showed before the change. It can be older than what is stored, and is
 * what lets the server tell this change apart from the changes of others.
 */
export function savePost(
  db: Db,
  id: string,
  from: Segment[],
  to: Segment[],
  dropCopies: string[] = [],
): Promise<number> {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    const last = await lastUnsent(db, "post", id);
    if (last?.change.type === "save_post" && isSame(last.change.segments, from)) {
      last.change.segments = to;
      last.change.drop_copies.push(...dropCopies);
      await db.outbox.put(last);
    } else {
      await queue(db, "post", id, {
        id: newId(),
        type: "save_post",
        post: id,
        base: from,
        segments: to,
        drop_copies: dropCopies,
      });
    }
    return updateLocal(db, "post", id, (post) => ({
      ...post,
      segments: to,
      copies: post?.copies.filter((copy) => !dropCopies.includes(copy.id)) ?? [],
      deleted_at: null,
    }));
  });
}

/** `savePost` brings the post back. */
export function deletePost(db: Db, id: string, segments: Segment[]): Promise<number> {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    await queue(db, "post", id, { id: newId(), type: "delete_post", post: id, segments });
    return updateLocal(db, "post", id, (post) => ({
      copies: [],
      ...post,
      segments,
      deleted_at: Math.floor(Date.now() / 1000),
    }));
  });
}

export function saveAltText(
  db: Db,
  media: string,
  post: string,
  from: string,
  to: string,
): Promise<number> {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    const last = await lastUnsent(db, "media", media);
    if (last?.change.type === "save_alt_text" && last.change.text === from) {
      last.change.text = to;
      await db.outbox.put(last);
    } else {
      await queue(db, "media", media, {
        id: newId(),
        type: "save_alt_text",
        media,
        post,
        base: from,
        text: to,
      });
    }
    return updateLocal(db, "media", media, (current) => {
      if (!current) {
        throw new Error("This image does not exist any more.");
      }
      return { ...current, alt_text: to };
    });
  });
}

/** Stores a file until it can be uploaded. Use the id in a `savePost` in the same transaction. */
export async function addMedia(db: Db, id: string, file: File) {
  if (!(await db.blobs.get(id))) {
    await db.blobs.add({ id, blob: file });
  }
  await queue(db, "media", id, { id: newId(), type: "upload", name: file.name });
  await updateLocal(
    db,
    "media",
    id,
    (): Media => ({ mime: file.type, size: file.size, width: null, height: null, alt_text: "" }),
  );
}

export function isSame(a: Segment[], b: Segment[]) {
  return JSON.stringify(a) === JSON.stringify(b);
}

async function queue(db: Db, entity: Entity, row: string, change: Waiting["change"]) {
  await db.outbox.add({ entity, row, change, sent: false });
}

/** The change that a new one can still be added to, if there is one. */
async function lastUnsent(db: Db, entity: Entity, row: string) {
  const last = await db.outbox.where("[entity+row]").equals([entity, row]).last();
  return last?.sent ? undefined : last;
}

async function updateLocal<E extends Entity>(
  db: Db,
  entity: E,
  id: string,
  update: (current: Entities[E] | null) => Entities[E],
) {
  const row = (await getRow(db, entity, id)) ?? emptyRow(entity, id);
  row.local = update(view(row));
  return putRow(db, row);
}
