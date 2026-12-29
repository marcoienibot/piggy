import {
  type Db,
  type Entities,
  type Entity,
  emptyRow,
  getRow,
  type Post,
  putRow,
  type Segment,
  type StoredFile,
  view,
  type Waiting,
} from "./db";
import { newId } from "./ids";
import { isSame, mediaOf, without } from "./segments";

/**
 * Every change the user makes goes through one of these functions. Each stores the change where the
 * page reads it and queues it for the server, in one transaction. They return the new version of the row.
 */

let lastChange: Promise<unknown> = Promise.resolve();

/** Stores the changes of this tab in the order in which the user made them, one at a time. */
export function inOrder<T>(change: () => Promise<T>): Promise<T> {
  const result = lastChange.then(change);
  lastChange = result.catch(() => {});
  return result;
}

/**
 * `from` is what the editor showed before the change. It can be older than what is stored, and is
 * what lets the server tell this change apart from the changes of others. To add a file, put it into
 * `blobs` and then use its id.
 */
export function savePost(
  db: Db,
  id: string,
  from: Segment[],
  to: Segment[],
  dropCopies: string[] = [],
): Promise<number> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const [before, after] = [mediaOf(from), mediaOf(to)];
    for (const media of after.filter((media) => !before.includes(media))) {
      await queueUpload(db, media);
    }
    const removed = before.filter((media) => !after.includes(media));
    const altTexts = await altTextsOf(db, removed);
    const last = await lastUnsent(db, "post", id);
    if (
      last?.change.type === "save_post" &&
      isSame(last.change.segments, from) &&
      !(await hasLaterAltText(db, last.n, last.change.base, removed))
    ) {
      last.change.segments = to;
      Object.assign(last.change.alt_texts, altTexts);
      last.change.drop_copies.push(...dropCopies);
      await db.outbox.put(last);
    } else {
      await queue(db, "post", id, {
        id: newId(),
        type: "save_post",
        post: id,
        base: from,
        segments: to,
        alt_texts: altTexts,
        add_copies: [],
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

/** `post` is what the user saw. `restorePost` brings it back. */
export function deletePost(
  db: Db,
  id: string,
  { segments, copies }: Pick<Post, "segments" | "copies">,
): Promise<number> {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    await queue(db, "post", id, {
      id: newId(),
      type: "delete_post",
      post: id,
      segments,
      alt_texts: await altTextsOf(db, mediaOf(segments)),
      copies: copies.map(({ id }) => id),
    });
    return updateLocal(db, "post", id, () => ({
      segments,
      copies,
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
  dropCopies: string[] = [],
): Promise<number> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const segments = view(await getRow(db, "post", post))?.segments;
    if (dropCopies.length > 0 && segments) {
      await savePost(db, post, segments, segments, dropCopies);
    }
    const last = await lastUnsent(db, "media", media);
    if (
      last?.change.type === "save_alt_text" &&
      last.change.text === from &&
      !(await isNamedLater(db, last.n, post, media))
    ) {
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

/** A file with what is needed to add it again. */
export interface KeptFile extends StoredFile {
  alt_text: string;
}

/**
 * The files of a post that are stored here. Take them before a change that removes them: a file that is
 * not on the server yet is gone from here soon after.
 */
export function filesOf(db: Db, segments: Segment[]): Promise<KeptFile[]> {
  return db.transaction("r", db.rows, db.blobs, async () => {
    const files: KeptFile[] = [];
    for (const id of mediaOf(segments)) {
      const media = view(await getRow(db, "media", id));
      const stored = await db.blobs.get(id);
      if (media && stored) {
        files.push({ ...stored, alt_text: media.alt_text });
      }
    }
    return files;
  });
}

export function restorePost(db: Db, id: string, segments: Segment[], files: KeptFile[]) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    // A file that was not uploaded before the deletion is new for the server.
    const waiting = await db.outbox.where("[entity+row]").equals(["post", id]).toArray();
    const known = [
      ...((await getRow(db, "post", id))?.server?.segments ?? []),
      ...waiting.flatMap(({ change }) => (change.type === "save_post" ? change.segments : [])),
    ];
    const missing = mediaOf(segments).filter((media) => !mediaOf(known).includes(media));
    const from = without(segments, new Set(missing));
    await saveWithFiles(db, id, from, segments, files);
  });
}

/**
 * Puts a post back into a thread. It can be there again, because another device changed it. Then it gets
 * the files that it does not have, and the text goes to the server as one that was written separately.
 */
export function restoreSegment(
  db: Db,
  id: string,
  segment: Segment,
  index: number,
  files: KeptFile[],
) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const now = view(await getRow(db, "post", id))?.segments ?? [];
    const there = now.find(({ id }) => id === segment.id);
    if (!there) {
      await saveWithFiles(db, id, now, now.toSpliced(index, 0, segment), files);
      return;
    }
    const hasText = there.text.includes(segment.text);
    const from = now.map((other) => (other === there && !hasText ? { ...there, text: "" } : other));
    const media_ids = [...new Set([...there.media_ids, ...segment.media_ids])];
    const text = hasText ? there.text : segment.text;
    const to = now.map((other) => (other === there ? { ...there, text, media_ids } : other));
    if (!isSame(from, to)) {
      await saveWithFiles(db, id, from, to, files);
    }
  });
}

/** `savePost`, after adding the files again that are gone by now. */
export function saveWithFiles(
  db: Db,
  id: string,
  from: Segment[],
  to: Segment[],
  files: KeptFile[],
) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const texts: [media: string, text: string][] = [];
    for (const { alt_text, ...file } of files) {
      const row = await getRow(db, "media", file.id);
      if (!row) {
        await db.blobs.put(file);
      }
      // The file can have reached the server without its alt text.
      if (!view(row)?.alt_text) {
        texts.push([file.id, alt_text]);
      }
    }
    await savePost(db, id, from, to);
    for (const [media, text] of texts.filter(([, text]) => text)) {
      await saveAltText(db, media, id, "", text);
    }
  });
}

/** Does nothing if the file is known already, for example because another device added it. */
async function queueUpload(db: Db, id: string) {
  const stored = await db.blobs.get(id);
  if (!stored || (await getRow(db, "media", id))) {
    return;
  }
  const { blob, name = "image" } = stored;
  await queue(db, "media", id, { id: newId(), type: "upload", name });
  await updateLocal(db, "media", id, () => ({
    mime: blob.type,
    size: blob.size,
    width: null,
    height: null,
    alt_text: "",
  }));
}

async function queue(db: Db, entity: Entity, row: string, change: Waiting["change"]) {
  await db.outbox.add({ entity, row, change, sent: false });
}

async function altTextsOf(db: Db, images: string[]) {
  const altTexts: Record<string, string> = {};
  for (const image of images) {
    altTexts[image] = view(await getRow(db, "media", image))?.alt_text ?? "";
  }
  return altTexts;
}

/**
 * Whether the alt text of one of these images waits behind the change `n`. The server has to get it
 * before the removal of the image, unless it never gets to know the image.
 */
async function hasLaterAltText(db: Db, n: number, base: Segment[], images: string[]) {
  for (const image of images) {
    const isKnown = mediaOf(base).includes(image) || (await getRow(db, "media", image))?.server;
    const waiting = await db.outbox.where("[entity+row]").equals(["media", image]).toArray();
    const isLater = ({ n: other, change }: Waiting) => other > n && change.type === "save_alt_text";
    if (isKnown && waiting.some(isLater)) {
      return true;
    }
  }
  return false;
}

/** Whether a change of the post waits behind the change `n` and says which alt text the user saw. */
async function isNamedLater(db: Db, n: number, post: string, image: string) {
  const waiting = await db.outbox.where("[entity+row]").equals(["post", post]).toArray();
  return waiting.some(
    ({ n: later, change }) => later > n && "alt_texts" in change && image in change.alt_texts,
  );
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
