import {
  AI_SETTINGS,
  type Db,
  type Delivery,
  type Entity,
  emptyRow,
  getRow,
  isByAi,
  type Media,
  type Mutation,
  POSTING_TIMES,
  type Post,
  type Publish,
  putRow,
  type Row,
  rowsOf,
  type SaveVariant,
  type Segment,
  type Variant,
  view,
  type Waiting,
  type WireRow,
} from "./db";
import { newId } from "./ids";
import { isEqual, isSame, isText, mediaOf, uses, without } from "./segments";

/**
 * What the engine reads from and writes to IndexedDB. Each function is one transaction, so that a
 * crash, another tab or a keystroke can never come in between.
 */

/** `resent`: an earlier push with it got no answer, so the server may know what it asks for. */
export type Pushed = Mutation & { resent?: true };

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
 * at the end of the outbox adds them later. But nothing is published before the server has all of it.
 */
export function takeBatch(db: Db, maxCount: number): Promise<Pushed[]> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const waiting = await waitingChanges(db);
    const uploading = new Set(
      waiting.filter(({ change }) => change.type === "upload").map(({ row }) => row),
    );
    const batch: Pushed[] = [];
    let length = 0;
    /** The posts that the server does not have completely after this batch. */
    const incomplete = new Set<string>();
    /** The posts that wait to be published. What comes after that would change what is published. */
    const held = new Set<string>();
    /** The address book waits for those too, and what is published after that waits for the address book. */
    let holdsPeople = false;
    /** From here on, everything has to stay behind the changes that add files later. */
    let moved = Number.POSITIVE_INFINITY;
    for (const [index, entry] of waiting.entries()) {
      const { change } = entry;
      const post = postOf(entry);
      if (change.type === "upload" || uploading.has(entry.row) || held.has(post)) {
        continue;
      }
      if (entry.entity === "person" && held.size > 0) {
        holdsPeople = true;
        continue;
      }
      if (
        change.type === "publish" &&
        (holdsPeople || incomplete.has(post) || publishes(change, uploading))
      ) {
        held.add(post);
        continue;
      }

      let now: Mutation = change;
      let later: Mutation | undefined;
      let heirs: [file: string, heir: Waiting][] = [];
      if (isText(change) && change.segments && uses(change.segments, uploading)) {
        const isSamePost = ({ row }: Waiting) => row === entry.row;
        const behind = waiting.slice(index + 1).filter((other) => postOf(other) === post);
        const [beforePublish, fromPublish] = splitAtPublish(behind);
        const next = beforePublish.filter((other) => isSameText(other, entry));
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
          !(
            change.type === "save_post" && change.add_copies.length + change.drop_copies.length > 0
          );
        incomplete.add(post);
        if (onlyAddsFiles && !isDeleted) {
          continue;
        }
        now = { ...change, segments };
        if (uses(rest, uploading)) {
          later = { ...change, alt_texts: {}, id: newId(), base: segments, segments: rest };
          if (later.type === "save_post") {
            Object.assign(later, { add_copies: [], drop_copies: [] });
          }
          moved = Math.min(moved, fromPublish[0]?.n ?? moved);
        }
      }

      length += JSON.stringify(now).length;
      if (batch.length > 0 && (batch.length === maxCount || length > MAX_BATCH_LENGTH)) {
        break;
      }
      batch.push(entry.sent ? { ...now, resent: true } : now);
      if (!entry.sent) {
        await db.outbox.put({ ...entry, change: now, sent: true });
      }
      if (later) {
        await db.outbox.add({ entity: entry.entity, row: entry.row, change: later, sent: false });
      }
      for (const [id, heir] of heirs) {
        if (isText(heir.change)) {
          // The server does not have the file yet, so for the server this change adds it. The changes after
          // this one start from a post that has it.
          heir.change.base = without(heir.change.base, new Set([id]));
          await db.outbox.put(heir);
        }
      }
    }
    await moveToEnd(db, moved, waiting.at(-1)?.n ?? 0);
    return batch;
  });
}

function knows({ change }: Waiting, media: string) {
  return isText(change) && (mediaOf(change.segments).includes(media) || media in change.alt_texts);
}

/** Whether both change the text of the same post, or of the same channel of it. */
function isSameText(a: Waiting, b: Waiting) {
  const channelOf = ({ change }: Waiting) => ("channel" in change ? change.channel : null);
  return a.row === b.row && isText(a.change) && channelOf(a) === channelOf(b);
}

export function publishes({ deliveries }: Publish, media: Set<string>) {
  const segments = deliveries.flatMap(({ segments }) => segments);
  return segments.some((segment) => segment.media.some(({ id }) => media.has(id)));
}

/** The post that a change belongs to. */
function postOf({ row, change }: Waiting) {
  return "post" in change ? change.post : row;
}

function splitAtPublish(entries: Waiting[]): [before: Waiting[], from: Waiting[]] {
  const index = entries.findIndex(({ change }) => change.type === "publish");
  return index < 0 ? [entries, []] : [entries.slice(0, index), entries.slice(index)];
}

/** Without what was sent, because more of it can be at the end already. */
export async function moveToEnd(db: Db, first: number, last: number) {
  const entries = db.outbox.where("n").between(first, last, true, true);
  for (const { n, ...entry } of await entries.filter(({ sent }) => !sent).toArray()) {
    await db.outbox.delete(n);
    await db.outbox.add(entry);
  }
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
      await db.meta.bulkDelete([SEEN, COMPLETE]);
      await db.rows.toCollection().modify({ seq: 0 });
      await sendDraftsAgain(db);
      await rowsOf(db, "channel").delete();
    }
    await storeRows(db, rows);
    await db.meta.put({ key: "cursor", value: startOver ? 0 : seq });
    const hasMore = startOver || rows.length > 0;
    if (!hasMore) {
      await db.meta.put({ key: COMPLETE, value: true });
    }
    return hasMore;
  });
}

const COMPLETE = "complete";

/** Whether this browser had everything from the server once. Before that, it cannot tell that there is no draft or account. */
export async function isComplete(db: Db) {
  return (await db.meta.get(COMPLETE)) !== undefined;
}

export interface NextUpload {
  id: string;
  blob: Blob | undefined;
  /** Whether the AI may write an alt text. That of the user can only follow after the image. */
  describe: boolean;
}

/** The next file to upload, except those in `skip`. */
export function nextUpload(db: Db, skip: Set<string> = new Set()): Promise<NextUpload | undefined> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const waiting = await waitingChanges(db);
    const next = waiting.find(({ row, change }) => change.type === "upload" && !skip.has(row));
    // They say whether the AI may see an image, and which one, so the server must know them first.
    if (!next || waiting.some(({ change }) => change.type === "save_ai_settings")) {
      return undefined;
    }
    const media = view(await getRow(db, "media", next.row));
    return {
      id: next.row,
      blob: (await db.blobs.get(next.row))?.blob,
      describe: !media?.alt_text,
    };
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
  const files = new Set([media]);
  const isDeleted = (post: string) =>
    waiting.findLast(({ row }) => row === post)?.change.type === "delete_post";
  return waiting.some(
    ({ row, change }) =>
      (change.type === "publish" && publishes(change, files)) ||
      (isText(change) && uses(change.segments, files) && !isDeleted(row)),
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
    for (const { n, row, change } of await db.outbox.toArray()) {
      if (change.type === "publish" && publishes(change, new Set([id]))) {
        await db.outbox.delete(n);
        const error = "One of its images or videos was not uploaded.";
        await db.failures.put({ id: change.id, error, change });
        await settle(db, "post", row);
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
  const sendAltTexts = async (post: string, segments: Segment[] | null) => {
    for (const media of mediaOf(segments).filter((id) => !images.has(id))) {
      images.add(media);
      const server = (await getRow(db, "media", media))?.server;
      if (server?.alt_text) {
        const { alt_text: text } = server;
        const by_ai = isByAi(server);
        const change = { type: "save_alt_text" as const, media, post, base: "", text, by_ai };
        await sendAgain(db, "media", media, change);
      }
    }
  };
  for (const row of (await rowsOf(db, "post").toArray()) as Row<"post">[]) {
    const { id: post, server } = row;
    if (!server || (server.deleted_at && !row.local)) {
      continue;
    }
    const { segments, copies, channels = [], variants = {}, origin } = server;
    await sendAgain(db, "post", post, {
      type: "save_post",
      post,
      base: [],
      segments,
      alt_texts: {},
      add_copies: copies,
      drop_copies: [],
      origin,
    });
    await sendAltTexts(post, segments);
    if (channels.length > 0) {
      await sendAgain(db, "post", post, { type: "save_channels", post, add: channels, remove: [] });
    }
    for (const [channel, variant] of Object.entries(variants)) {
      await sendVariantAgain(db, post, channel, variant);
      await sendAltTexts(post, variant.segments);
    }
  }
  await sendDeliveriesAgain(db);
  await sendAiAgain(db);
  await sendPostingTimesAgain(db);
  await sendPeopleAgain(db);
  await sendGroupsAgain(db);
  for (const { entity, row, change, sent } of waiting) {
    if (change.type === "publish" && sent) {
      await restoreSentDeliveries(db, change);
      continue;
    }
    // A new time can name a request that was not sent yet. It stays the same itself, because a later one can name it, and a
    // server that did it before may have sent the post.
    if (!sent || change.type === "reschedule") {
      await db.outbox.add({ entity, row, change, sent });
    } else {
      // As a new change, because it can get other files now.
      await db.outbox.add({ entity, row, change: { ...change, id: newId() }, sent: false });
    }
    if (isText(change)) {
      // It can bring back an image that the server had no post for.
      await sendAltTexts(change.post, change.segments);
    }
  }
  // The next pull drops the uploads of the files that the server still has.
  for (const row of (await rowsOf(db, "media").toArray()) as Row<"media">[]) {
    const file = await db.blobs.get(row.id);
    if (row.server && file) {
      await sendAgain(db, "media", row.id, { type: "upload", name: file.name ?? "image" });
      await forgetServer(db, row);
    }
  }
}

async function sendVariantAgain(db: Db, post: string, channel: string, variant: Variant) {
  const { segments, settings, reminder } = variant;
  if (segments) {
    const change = { type: "save_variant" as const, post, channel, base: null, segments };
    await sendAgain(db, "post", post, { ...change, alt_texts: {} });
  }
  if (Object.keys(settings).length > 0 || reminder !== null) {
    await sendAgain(db, "post", post, { type: "save_settings", post, channel, settings, reminder });
  }
}

/** The AI buttons and settings. */
async function sendAiAgain(db: Db) {
  for (const { id, server } of (await rowsOf(db, "ai_action").toArray()) as Row<"ai_action">[]) {
    if (server) {
      await sendAgain(db, "ai_action", id, { ...server, type: "save_ai_action", action: id });
    }
  }
  const settings = (await getRow(db, "ai_settings", AI_SETTINGS))?.server;
  if (settings) {
    await sendAgain(db, "ai_settings", AI_SETTINGS, { ...settings, type: "save_ai_settings" });
  }
}

async function sendPostingTimesAgain(db: Db) {
  const server = (await getRow(db, "posting_times", POSTING_TIMES))?.server;
  if (server) {
    const change = { type: "save_posting_times" as const, add: server.times, remove: {} };
    await sendAgain(db, "posting_times", POSTING_TIMES, change);
  }
}

async function sendPeopleAgain(db: Db) {
  for (const { id, server } of (await rowsOf(db, "person").toArray()) as Row<"person">[]) {
    if (server) {
      await sendAgain(db, "person", id, {
        ...server,
        type: "save_person",
        person: id,
        is_new: true,
      });
    }
  }
}

async function sendGroupsAgain(db: Db) {
  for (const { id, server } of (await rowsOf(db, "group").toArray()) as Row<"group">[]) {
    if (server) {
      const { name, channels: add } = server;
      await sendAgain(db, "group", id, { type: "save_group", group: id, name, add, is_new: true });
    }
  }
}

/** Without these, a server that lost them would publish the same post once more. */
async function sendDeliveriesAgain(db: Db) {
  for (const row of (await rowsOf(db, "delivery").toArray()) as Row<"delivery">[]) {
    const delivery = view(row);
    const isOver = delivery?.state === "failed" || delivery?.state === "canceled";
    if (delivery && (!isOver || (await isByPiggy(db, delivery)))) {
      const change = { type: "restore_delivery" as const, delivery: { id: row.id, ...delivery } };
      await sendAgain(db, "delivery", row.id, change);
    }
    await forgetServer(db, row);
  }
}

/** Such a post can still wait for its time in a backup. Then only the browser knows that it must not go out any more. */
async function isByPiggy(db: Db, { channel }: Delivery) {
  return view(await getRow(db, "channel", channel))?.service === "direct";
}

/** The server may have published this before it lost it, and it would not know. */
async function restoreSentDeliveries(
  db: Db,
  { id: request, post, at, requested_at, deliveries }: { id: string } & Publish,
) {
  for (const { channel, reminder, texts_with_names, ...content } of deliveries) {
    const id = newId();
    const local: Delivery = {
      post,
      channel,
      request,
      state: "unknown",
      // By the clock of this device. The server corrects it, like that of a `publish`.
      requested_at: Math.floor(requested_at / 1000),
      due_at: at,
      published_at: null,
      reminder,
      canceling: false,
      error: null,
      retry_at: null,
      // The server looks for it as soon as it gets this.
      check_at: Math.floor(Date.now() / 1000),
      url: null,
      remote_id: null,
      // There is no `key`. That tells the server that this `publish` may never have arrived.
      content,
      texts_with_names,
    };
    await putRow(db, { ...emptyRow("delivery", id), local });
    await sendAgain(db, "delivery", id, {
      type: "restore_delivery",
      delivery: { id, ...local },
    });
  }
}

type WithoutId<T> = T extends unknown ? Omit<T, "id"> : never;

async function sendAgain(db: Db, entity: Entity, id: string, change: WithoutId<Waiting["change"]>) {
  await db.outbox.add({ entity, row: id, change: { id: newId(), ...change }, sent: false });
  const row = await db.rows.get([entity, id]);
  if (row && !row.local) {
    await putRow(db, { ...row, local: row.server });
  }
}

/** A row that the server does not send again goes away once nothing waits for it. */
async function forgetServer(db: Db, { entity, id }: Row) {
  const row = await db.rows.get([entity, id]);
  if (row) {
    await settleRow(db, row, { server: null });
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
    const isUsed = isText(change) && (uses(change.base, media) || uses(change.segments, media));
    if (!isUsed || entry.sent) {
      continue;
    }
    // Both kinds of change have the same fields for the text, but only one of them can have `null`.
    const text: Pick<SaveVariant, "base" | "segments"> = change;
    text.base = without(text.base, media);
    text.segments = without(text.segments, media);
    await db.outbox.put(entry);
    const row = await getRow(db, "post", entry.row);
    if (row?.local) {
      const local = withoutMedia(row.local, media);
      await putRow(db, { ...row, local }, !isEqual(local, row.local));
    }
  }
}

function withoutMedia(post: Post, media: Set<string>): Post {
  const variants = Object.entries(post.variants).map(([channel, variant]) => [
    channel,
    { ...variant, segments: without(variant.segments, media) },
  ]);
  return {
    ...post,
    segments: without(post.segments, media),
    variants: Object.fromEntries(variants),
  };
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
      await settleRow(db, row, { seq, server: data });
      stored.push(id);
    }
  }
  return stored;
}

export async function settle(db: Db, entity: Entity, id: string) {
  const row = await db.rows.get([entity, id]);
  if (row) {
    await settleRow(db, row);
  }
}

/** Stores a row, and shows the server's version unless changes of the row are still waiting. */
async function settleRow(db: Db, before: Row, change: Partial<Row> = {}) {
  const row = { ...before, ...change };
  const { entity, id } = row;
  const waiting = await db.outbox.where("[entity+row]").equals([entity, id]).count();
  if (waiting === 0) {
    row.local = null;
  }
  if (row.server || row.local) {
    await putRow(db, row, !isEqual(contentOf(before), contentOf(row)));
    return;
  }
  await db.rows.delete([entity, id]);
  if (entity === "media") {
    await db.blobs.delete(id);
  }
}

/** What the user can change in a post. The server adds more to it, which is no news. */
function contentOf(row: Row) {
  const post = row.entity === "post" ? view(row as Row<"post">) : null;
  return post && [post.segments, post.channels, post.variants];
}
