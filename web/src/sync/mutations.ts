import {
  type ActionChanges,
  AI_SETTINGS,
  type AiSettings,
  type Asked,
  type Choices,
  type Copy,
  type Db,
  type Delivery,
  type Entities,
  type Entity,
  editedAt,
  emptyRow,
  type GroupChanges,
  getRow,
  isByAi,
  type Named,
  NO_CHANNELS,
  type PersonChanges,
  POSTING_TIMES,
  type Post,
  type Publish,
  putRow,
  type SavePostingTimes,
  type SaveSettings,
  type Segment,
  type Settings,
  type StoredFile,
  type Times,
  type Variant,
  view,
  type Waiting,
} from "./db";
import { newId } from "./ids";
import { moveToEnd, publishes, settle } from "./outbox";
import {
  asTyped,
  firstSegment,
  isEqual,
  isSame,
  isText,
  joined,
  mediaOf,
  type Piece,
  segmentsOf,
  uses,
  without,
} from "./segments";

/**
 * Every change the user makes goes through one of these functions. Each stores the change where the
 * page reads it and queues it for the server, in one transaction. They return the new version of the row.
 */

let lastChange: Promise<unknown> = Promise.resolve();
let changeCount = 0;

/** Tells an editor whether something else came after its own last change. */
export function countChanges() {
  return changeCount;
}

/** Stores the changes of this tab in the order in which the user made them, one at a time. */
export function inOrder<T>(change: () => Promise<T>): Promise<T> {
  changeCount++;
  const result = lastChange.then(change);
  lastChange = result.catch(() => {});
  return result;
}

/**
 * `from` is what the editor showed before the change. It can be older than what is stored, and is
 * what lets the server tell this change apart from the changes of others. To add a file, put it into
 * `blobs` and then use its id. `origin` is for a new post.
 */
export function savePost(
  db: Db,
  id: string,
  from: Segment[],
  to: Segment[],
  dropCopies: string[] = [],
  addCopies: Copy[] = [],
  origin?: string | null,
): Promise<number> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const removed = await changeMedia(db, from, to);
    const altTexts = await altTextsOf(db, removed);
    const last = await lastUnsent(db, "post", id);
    if (
      last?.change.type === "save_post" &&
      // In one change, the server would see that it still has the copy, and then drop it.
      addCopies.length === 0 &&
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
        add_copies: addCopies,
        drop_copies: dropCopies,
        origin,
      });
    }
    return updatePost(db, id, (post) => ({
      ...post,
      ...(origin && { origin }),
      segments: to,
      copies: [...post.copies.filter((copy) => !dropCopies.includes(copy.id)), ...addCopies],
    }));
  });
}

/**
 * Gives a channel a text of its own, or takes it away with `null`. `from` is what the editor showed:
 * `null` if that was the text of the post.
 */
export function saveVariant(
  db: Db,
  id: string,
  channel: string,
  from: Segment[] | null,
  to: Segment[] | null,
  dropCopies: string[] = [],
): Promise<number> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const segments = view(await getRow(db, "post", id))?.segments;
    if (dropCopies.length > 0 && segments) {
      await savePost(db, id, segments, segments, dropCopies);
    }
    const removed = await changeMedia(db, from, to);
    const altTexts = await altTextsOf(db, removed);
    const last = await lastUnsent(db, "post", id);
    if (
      last?.change.type === "save_variant" &&
      last.change.channel === channel &&
      isSame(last.change.segments, from) &&
      !(await hasLaterAltText(db, last.n, last.change.base, removed))
    ) {
      last.change.segments = to;
      Object.assign(last.change.alt_texts, altTexts);
      await db.outbox.put(last);
    } else {
      await queue(db, "post", id, {
        id: newId(),
        type: "save_variant",
        post: id,
        channel,
        base: from,
        segments: to,
        alt_texts: altTexts,
      });
    }
    return updateVariant(db, id, channel, (variant) => ({ ...variant, segments: to }));
  });
}

/** `savePost`, or `saveVariant` if there is a channel. */
export function saveText(
  db: Db,
  id: string,
  channel: string | null,
  from: Segment[],
  to: Segment[],
  dropCopies: string[] = [],
) {
  return channel
    ? saveVariant(db, id, channel, from, to, dropCopies)
    : savePost(db, id, from, to, dropCopies);
}

/** Merges into the settings that the channel has. `null` removes one. */
export function saveSettings(
  db: Db,
  id: string,
  channel: string,
  { settings = {}, reminder }: Partial<Pick<SaveSettings, "settings" | "reminder">>,
): Promise<number> {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    const last = await lastUnsent(db, "post", id);
    if (last?.change.type === "save_settings" && last.change.channel === channel) {
      Object.assign(last.change.settings, settings);
      last.change.reminder = reminder === undefined ? last.change.reminder : reminder;
      await db.outbox.put(last);
    } else {
      const change = { type: "save_settings" as const, post: id, channel, settings, reminder };
      await queue(db, "post", id, { id: newId(), ...change });
    }
    return updateVariant(db, id, channel, (variant) => ({
      ...variant,
      settings: merged(variant.settings, settings),
      reminder: reminder === undefined ? variant.reminder : reminder,
    }));
  });
}

function merged(settings: Settings, change: Settings): Settings {
  const all = Object.entries({ ...settings, ...change });
  return Object.fromEntries(all.filter(([, value]) => value !== null));
}

/** `settings` are for the channels that are new to the post. */
export function addChannel(db: Db, id: string, channel: string, settings: Settings) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const post = view(await getRow(db, "post", id));
    if (!post) {
      // The server refuses channels for a post that it does not have. If it has the post, and only this browser does not,
      // this is no edit, and adds nothing to the text.
      const blank = [firstSegment(id)];
      await savePost(db, id, blank, blank);
    }
    const isNew = !post?.variants[channel];
    await saveChannels(db, id, [channel], []);
    if (isNew && Object.keys(settings).length > 0) {
      await saveSettings(db, id, channel, { settings });
    }
  });
}

/** Adds all of them at once, so that the page never shows only some of them, ready to publish. */
export function addChannels(db: Db, id: string, channels: [channel: string, settings: Settings][]) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    for (const [channel, settings] of channels) {
      await addChannel(db, id, channel, settings);
    }
  });
}

export function removeChannel(db: Db, id: string, channel: string) {
  return db.transaction("rw", db.rows, db.outbox, () => saveChannels(db, id, [], [channel]));
}

/** All at once. `change` gets the post as it is by then, because quick presses are ahead of the page. */
export function changeChannels(
  db: Db,
  id: string,
  change: (post: Post) => Promise<{
    /** With all the settings that they have from then on. */
    add: [channel: string, Choices][];
    remove: string[];
  }>,
) {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    const post = view(await getRow(db, "post", id));
    const { add, remove } = post ? await change(post) : { add: [], remove: [] };
    if (add.length + remove.length > 0) {
      const added = add.map(([channel]) => channel);
      await saveChannels(db, id, added, remove);
    }
    for (const [channel, { settings, reminder }] of add) {
      const old = post?.variants[channel] ?? { settings: {}, reminder: null };
      if (!isEqual(old.settings, settings) || old.reminder !== reminder) {
        const none = Object.keys(old.settings).map((name) => [name, null]);
        const all = { ...Object.fromEntries(none), ...settings };
        await saveSettings(db, id, channel, { settings: all, reminder });
      }
    }
  });
}

async function saveChannels(db: Db, id: string, add: string[], remove: string[]) {
  const last = await lastUnsent(db, "post", id);
  if (last?.change.type === "save_channels") {
    const { change } = last;
    const isElse = (channel: string) => !add.includes(channel) && !remove.includes(channel);
    change.add = [...change.add.filter(isElse), ...add];
    change.remove = [...change.remove.filter(isElse), ...remove];
    await db.outbox.put(last);
  } else {
    await queue(db, "post", id, { id: newId(), type: "save_channels", post: id, add, remove });
  }
  await updatePost(db, id, (post) => ({
    ...post,
    channels: [
      ...post.channels.filter((channel) => !remove.includes(channel)),
      ...add.filter((channel) => !post.channels.includes(channel)),
    ],
  }));
}

/** It waits until the server has everything that belongs to it. A second tap must not ask for it twice. */
export function publish(
  db: Db,
  post: string,
  { at, deliveries }: Pick<Publish, "at" | "deliveries">,
) {
  return db.transaction("rw", db.outbox, async () => {
    const waiting = await db.outbox.where("[entity+row]").equals(["post", post]).toArray();
    const asked = waiting.flatMap(({ change }) =>
      change.type === "publish" ? change.deliveries.map(({ channel }) => channel) : [],
    );
    const rest = deliveries.filter(({ channel }) => !asked.includes(channel));
    if (rest.length > 0) {
      await queue(db, "post", post, {
        id: newId(),
        type: "publish",
        post,
        at,
        requested_at: Date.now(),
        deliveries: rest,
      });
    }
  });
}

/**
 * Gives a post that waits for its time another one, without taking it back. If one request has the whole post and was not
 * sent yet, it only changes here. Everything else is up to the server, because the post can be going out.
 *
 * It takes the place of an earlier new time that was not sent. The server would refuse one that is about another if it
 * refused that, or if its time has passed by then.
 */
export function reschedule(db: Db, post: string, asked: Asked[], at: number | null) {
  return db.transaction("rw", db.outbox, async () => {
    const time = { id: newId(), at, requested_at: Date.now() };
    const changes = db.outbox.where("[entity+row]").equals(["post", post]);
    const waiting = await changes.toArray();
    const known = await dropNewTimes(db, waiting, asked);
    // What is left of it is about channels where the post does not wait any more. Another tab can have queued one that the
    // user did not see here. That one stays.
    const isReplaced = ({ change, sent }: Waiting) =>
      change.type === "reschedule" && !sent && asked.some(({ request }) => request === change.id);
    await changes.filter(isReplaced).delete();
    const entry = waiting.find(({ change }) => known.every(({ request }) => request === change.id));
    // Then the id of the request has to stay.
    const isNamed = waiting.some(
      ({ change }) =>
        change.type === "reschedule" &&
        change.deliveries.some(({ request }) => request === entry?.change.id),
    );
    if (entry?.change.type === "publish" && !entry.sent && !isNamed) {
      await db.outbox.put({ ...entry, change: { ...entry.change, ...time } });
    } else {
      const deliveries = known.map((one) => nameOf(waiting, one));
      await queue(db, "post", post, { type: "reschedule", post, ...time, deliveries });
    }
  });
}

/**
 * Takes a post back from channels. Returns those that the server has to take back, because it may have
 * the post for them already.
 */
export function unschedule<A extends Asked>(db: Db, post: string, asked: A[]): Promise<A[]> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const waiting = await db.outbox.where("[entity+row]").equals(["post", post]).toArray();
    let rest = await dropNewTimes(db, waiting, asked);
    for (const entry of waiting) {
      const { change, sent, n } = entry;
      if (change.type !== "publish" || sent) {
        continue;
      }
      const here = rest.filter(({ request }) => request === change.id);
      const isTaken = (channel: string) => here.some((taken) => taken.channel === channel);
      rest = rest.filter((other) => !here.includes(other));
      change.deliveries = change.deliveries.filter(({ channel }) => !isTaken(channel));
      await (change.deliveries.length > 0 ? db.outbox.put(entry) : db.outbox.delete(n));
    }
    if (rest.length > 0) {
      const deliveries = rest.map((one) => nameOf(waiting, one));
      // The server only moves a post as a whole, and at the new time it can be too late to take anything back. So the new
      // time of the other channels comes after this.
      const isMove = ({ change, sent }: Waiting) => change.type === "reschedule" && !sent;
      const ofPost = db.outbox.where("[entity+row]").equals(["post", post]);
      const move = await ofPost.filter(isMove).first();
      const last = await db.outbox.orderBy("n").last();
      await queue(db, "post", post, { id: newId(), type: "unschedule", post, deliveries });
      if (move && last) {
        await moveToEnd(db, move.n, last.n);
      }
    }
    await settle(db, "post", post);
    return rest;
  });
}

/** What the server knows something as, also if it refuses a new time that has no answer yet. */
function nameOf(waiting: Waiting[], { channel, request, earlier }: Named): Named {
  const change = waiting.find(({ change }) => change.id === request)?.change;
  const before =
    change?.type === "reschedule" && change.deliveries.find((one) => one.channel === channel);
  // A new time that was dropped knew this already, and the one before it can have an answer by now.
  const all = earlier ?? (before && [before.request, ...(before.earlier ?? [])]);
  return { channel, request, ...(all && { earlier: all }) };
}

/** Drops a new time that was not sent yet. The server only knows the requests from before, so these are returned. */
async function dropNewTimes<A extends Asked>(db: Db, waiting: Waiting[], asked: A[]) {
  let known: (A & Named)[] = asked;
  for (const entry of waiting) {
    const { change, sent, n } = entry;
    if (change.type !== "reschedule" || sent) {
      continue;
    }
    const isAsked = ({ channel }: Asked) =>
      asked.some((one) => one.channel === channel && one.request === change.id);
    for (const { channel, ...names } of change.deliveries.filter(isAsked)) {
      known = known.map((one) => (one.channel === channel ? { ...one, ...names } : one));
    }
    change.deliveries = change.deliveries.filter((one) => !isAsked(one));
    await (change.deliveries.length > 0 ? db.outbox.put(entry) : db.outbox.delete(n));
  }
  return known;
}

/**
 * Starts a draft with what another post has, and returns its id. A file that is not on the server yet belongs to one
 * post, because the changes that wait for it do. So the draft gets a copy of it, with the same alt text.
 */
export function startDraft(
  db: Db,
  {
    segments,
    channels,
    variants,
    origin,
  }: Pick<Post, "segments" | "channels" | "variants" | "origin">,
): Promise<string> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const id = newId();
    const files = new Map<string, KeptFile>();
    for (const file of await filesOf(db, segmentsOf({ segments, variants }))) {
      if (!(await getRow(db, "media", file.id))?.server) {
        files.set(file.id, { ...file, id: newId() });
      }
    }
    const copied = (segments: Segment[]) =>
      segments.map(({ text, media_ids }) => ({
        id: newId(),
        text,
        media_ids: media_ids.map((media) => files.get(media)?.id ?? media),
      }));
    await saveWithFiles(db, id, [...files.values()], async () => {
      await savePost(db, id, [], copied(segments), [], [], origin);
      if (channels.length > 0) {
        await saveChannels(db, id, channels, []);
      }
      for (const [channel, { segments, settings, reminder }] of Object.entries(variants)) {
        if (segments) {
          await saveVariant(db, id, channel, null, copied(segments));
        }
        if (Object.keys(settings).length > 0 || reminder !== null) {
          await saveSettings(db, id, channel, { settings, reminder });
        }
      }
    });
    return id;
  });
}

/**
 * Starts a draft with the posts of a thread that did not get out, and returns its id. The user is done with the thread
 * then, so the channel is taken out of it, if they have not done that before.
 */
export function copyRest(
  db: Db,
  post: string,
  delivery: Pick<Delivery, "channel" | "parts" | "content" | "texts_with_names">,
): Promise<string> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const { channel, parts = [], content } = delivery;
    const id = await startDraft(db, {
      segments: asTyped(delivery)
        .slice(parts.length)
        .map(({ id, text, media }) => ({ id, text, media_ids: media.map(({ id }) => id) })),
      channels: [channel],
      variants: { [channel]: { segments: null, settings: content.settings, reminder: null } },
    });
    if (view(await getRow(db, "post", post))?.channels.includes(channel)) {
      await removeChannel(db, post, channel);
    }
    return id;
  });
}

export function resolveDelivery(
  db: Db,
  post: string,
  asked: Asked,
  published: boolean,
  url?: string,
) {
  return db.transaction("rw", db.outbox, async () => {
    const waiting = await db.outbox.where("[entity+row]").equals(["post", post]).toArray();
    return queue(db, "post", post, {
      id: newId(),
      type: "resolve_delivery",
      post,
      ...nameOf(waiting, asked),
      published,
      ...(url && { url }),
      requested_at: Date.now(),
    });
  });
}

/** `post` is what the user saw. `restorePost` brings it back. */
export function deletePost(
  db: Db,
  id: string,
  { segments, copies, variants = {} }: Pick<Post, "segments" | "copies"> & Partial<Post>,
): Promise<number> {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    const texts = Object.entries(variants).flatMap(([channel, { segments }]) =>
      segments ? [[channel, segments] as const] : [],
    );
    await queue(db, "post", id, {
      id: newId(),
      type: "delete_post",
      post: id,
      segments,
      alt_texts: await altTextsOf(db, mediaOf(segmentsOf({ segments, variants }))),
      copies: copies.map(({ id }) => id),
      variants: Object.fromEntries(texts),
    });
    return updatePost(db, id, (post) => ({
      ...post,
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
      last.change.post === post &&
      !last.change.by_ai &&
      last.change.text === from &&
      !(await isNamedLater(db, last.n, media))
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
      return { ...current, alt_text: to, alt_source: "user", alt_problem: null };
    });
  });
}

/** Changes the fields of an AI button that are in `changes`. */
export function saveAiAction(db: Db, action: string, changes: ActionChanges) {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    const change = { ...changes, id: newId(), type: "save_ai_action" as const, action };
    await queue(db, "ai_action", action, change);
    return updateLocal(db, "ai_action", action, (current) => ({ ...current, ...changes }));
  });
}

/** Makes a default AI button what it was, and removes another one. */
export function resetAiAction(db: Db, action: string) {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    await queue(db, "ai_action", action, { id: newId(), type: "reset_ai_action", action });
    return updateLocal(db, "ai_action", action, () => ({}));
  });
}

export function saveAiSettings(db: Db, changes: AiSettings) {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    const change = { ...changes, id: newId(), type: "save_ai_settings" as const };
    await queue(db, "ai_settings", AI_SETTINGS, change);
    return updateLocal(db, "ai_settings", AI_SETTINGS, (current) => ({ ...current, ...changes }));
  });
}

/** Adds days to posting times, and takes days away from them. A time without days is gone. */
export function savePostingTimes(
  db: Db,
  { add = {}, remove = {} }: Partial<Pick<SavePostingTimes, "add" | "remove">>,
) {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    const change = { id: newId(), type: "save_posting_times" as const, add, remove };
    await queue(db, "posting_times", POSTING_TIMES, change);
    return updateLocal(db, "posting_times", POSTING_TIMES, (current) => ({
      times: changeTimes(current?.times ?? {}, add, remove),
    }));
  });
}

/** Adds a day to a posting time, or takes it away if the time has it by then. */
export function togglePostingDay(db: Db, time: string, day: number) {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    const isThere = (await daysOf(db, time)).includes(day);
    await savePostingTimes(db, { [isThere ? "remove" : "add"]: { [time]: [day] } });
  });
}

/** Takes a posting time away, whatever its days are by then, and returns those. */
export function removePostingTime(db: Db, time: string): Promise<number[]> {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    const days = await daysOf(db, time);
    await savePostingTimes(db, { remove: { [time]: [1, 2, 3, 4, 5, 6, 7] } });
    return days;
  });
}

async function daysOf(db: Db, time: string) {
  return view(await getRow(db, "posting_times", POSTING_TIMES))?.times[time] ?? [];
}

function changeTimes(times: Times, add: Times, remove: Times): Times {
  const all = [...new Set([...Object.keys(times), ...Object.keys(add)])].map((time) => {
    const left = (times[time] ?? []).filter((day) => !remove[time]?.includes(day));
    return [time, [...new Set([...left, ...(add[time] ?? [])])].sort()] as const;
  });
  return Object.fromEntries(all.filter(([, days]) => days.length > 0));
}

/** Adds somebody to the address book, or changes what is in `changes`. */
export function savePerson(db: Db, person: string, changes: PersonChanges) {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    const change = { ...changes, id: newId(), type: "save_person" as const, person };
    await queue(db, "person", person, change);
    return updateLocal(db, "person", person, (current) => {
      const texts = Object.entries({ ...current?.texts, ...changes.texts });
      return {
        name: changes.name ?? current?.name ?? "",
        texts: Object.fromEntries(texts.flatMap(([id, text]) => (text ? [[id, text]] : []))),
      };
    });
  });
}

export function deletePerson(db: Db, person: string) {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    await queue(db, "person", person, { id: newId(), type: "delete_person", person });
    return updateLocal(db, "person", person, () => ({ name: "", texts: {} }));
  });
}

export function saveGroup(db: Db, group: string, changes: GroupChanges) {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    const change = { ...changes, id: newId(), type: "save_group" as const, group };
    await queue(db, "group", group, change);
    return updateLocal(db, "group", group, (current) => {
      const { add = [], remove = [] } = changes;
      const isElse = (channel: string) => !add.includes(channel) && !remove.includes(channel);
      return {
        name: changes.name ?? current?.name ?? "",
        channels: [...(current?.channels ?? []).filter(isElse), ...add],
      };
    });
  });
}

export function deleteGroup(db: Db, group: string) {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    await queue(db, "group", group, { id: newId(), type: "delete_group", group });
    return updateLocal(db, "group", group, () => ({ name: "", channels: [] }));
  });
}

/** A file with what is needed to add it again. */
export interface KeptFile extends StoredFile {
  /** Of the user. */
  alt_text: string;
}

/**
 * The files of a post that are stored here. Take them before a change that removes them: a file that is
 * not on the server yet is gone from here soon after.
 */
export function filesOf(db: Db, segments: Segment[]): Promise<KeptFile[]> {
  return db.transaction("r", db.rows, db.blobs, async () => {
    const files: KeptFile[] = [];
    for (const id of new Set(mediaOf(segments))) {
      const media = view(await getRow(db, "media", id));
      const stored = await db.blobs.get(id);
      if (media && stored) {
        files.push({ ...stored, alt_text: isByAi(media) ? "" : media.alt_text });
      }
    }
    return files;
  });
}

/** Brings back what the user saw before the deletion. */
export function restorePost(
  db: Db,
  id: string,
  segments: Segment[],
  files: KeptFile[],
  variants: Post["variants"] = {},
) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    // A file that was not uploaded before the deletion is new for the server.
    const waiting = await db.outbox.where("[entity+row]").equals(["post", id]).toArray();
    const known = [
      ...segmentsOf((await getRow(db, "post", id))?.server),
      ...waiting.flatMap(({ change }) => (isText(change) ? (change.segments ?? []) : [])),
    ];
    const shown = mediaOf(segmentsOf({ segments, variants }));
    const missing = new Set(shown.filter((id) => !mediaOf(known).includes(id)));
    await saveWithFiles(db, id, files, async () => {
      await savePost(db, id, without(segments, missing), segments);
      for (const [channel, { segments }] of Object.entries(variants)) {
        if (uses(segments, missing)) {
          await saveVariant(db, id, channel, without(segments, missing), segments);
        }
      }
    });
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
  channel: string | null = null,
) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const now = await textOf(db, id, channel);
    if (!now) {
      return;
    }
    const save = (from: Segment[], to: Segment[]) =>
      saveWithFiles(db, id, files, () => saveText(db, id, channel, from, to));
    const there = now.find(({ id }) => id === segment.id);
    if (!there) {
      await save(now, now.toSpliced(index, 0, segment));
      return;
    }
    const hasText = there.text.includes(segment.text);
    const from = now.map((other) => (other === there && !hasText ? { ...there, text: "" } : other));
    const media_ids = [...new Set([...there.media_ids, ...segment.media_ids])];
    const text = hasText ? there.text : segment.text;
    const to = now.map((other) => (other === there ? { ...there, text, media_ids } : other));
    if (!isSame(from, to)) {
      await save(from, to);
    }
  });
}

/** Puts the posts that a text was split into together again. */
export function joinSegments(db: Db, id: string, pieces: Piece[], channel: string | null = null) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const now = (await textOf(db, id, channel)) ?? [];
    const to = joined(now, pieces);
    if (to !== now) {
      await saveText(db, id, channel, now, to);
    }
  });
}

/**
 * Puts an image or a video back into the post of a thread. `segment` is that post before the removal, and `index`
 * its place, for when it is gone.
 */
export function restoreMedia(
  db: Db,
  id: string,
  segment: Segment,
  index: number,
  media: string,
  files: KeptFile[],
  channel: string | null = null,
) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const now = await textOf(db, id, channel);
    const there = now?.find(({ id }) => id === segment.id);
    if (!now || there?.media_ids.includes(media)) {
      return;
    }
    const place = segment.media_ids.indexOf(media);
    const to = there
      ? now.map((other) =>
          other === there
            ? { ...there, media_ids: there.media_ids.toSpliced(place, 0, media) }
            : other,
        )
      : now.toSpliced(index, 0, { ...segment, text: "", media_ids: [media] });
    await saveWithFiles(db, id, files, () => saveText(db, id, channel, now, to));
  });
}

/** Brings back copies that the user discarded. */
export function restoreCopies(db: Db, id: string, ...copies: Copy[]) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const segments = view(await getRow(db, "post", id))?.segments;
    if (segments) {
      const added = copies.map((copy) => ({ ...copy, id: newId() }));
      await savePost(db, id, segments, segments, [], added);
    }
  });
}

/**
 * Brings back a copy that the user put into `segment`, and the text that was there `before`. What the user
 * wrote there since then becomes another copy, and so does the text from before if that post is gone.
 */
export function restoreCopyOfText(
  db: Db,
  id: string,
  copy: Copy,
  { segment, before, channel }: { segment: string; before: string; channel: string | null },
) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const now = await textOf(db, id, channel);
    const there = now?.find(({ id }) => id === segment);
    if (now && there) {
      // It got a post of its own if the one that it belongs to is gone. A thread needs at least one post.
      const isExtra =
        segment !== copy.of && !before && there.media_ids.length === 0 && now.length > 1;
      const to = isExtra
        ? now.filter((other) => other !== there)
        : now.map((other) => (other === there ? { ...there, text: before } : other));
      await saveText(db, id, channel, now, to);
    }
    const others = there ? written(copy, before, there.text) : written(copy, "", before);
    await restoreCopies(db, id, copy, ...others);
  });
}

/** Like `restoreCopyOfText`, for the alt text of an image. */
export function restoreCopyOfAltText(db: Db, id: string, copy: Copy, before: string) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const now = view(await getRow(db, "media", copy.of))?.alt_text;
    if (now !== undefined) {
      await saveAltText(db, copy.of, id, now, before);
    }
    await restoreCopies(db, id, copy, ...written(copy, before, now));
  });
}

/** What the user made of a copy, as another one. */
function written(copy: Copy, before: string, now = ""): Copy[] {
  return now.trim() && now !== copy.text && now !== before ? [{ ...copy, text: now }] : [];
}

/** The text of a post, or the one that a channel has for itself. */
async function textOf(db: Db, id: string, channel: string | null) {
  const post = view(await getRow(db, "post", id));
  return channel ? post?.variants[channel]?.segments : (post?.segments ?? []);
}

/** Runs `save`, which puts files into a post, after adding those again that are gone by now. */
export function saveWithFiles(db: Db, id: string, files: KeptFile[], save: () => Promise<unknown>) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const texts: [media: string, text: string][] = [];
    for (const { alt_text, ...file } of files) {
      const row = await getRow(db, "media", file.id);
      if (!row) {
        await db.blobs.put(file);
      }
      // The file can have reached the server without its alt text. Then the AI may have written one.
      const now = view(row);
      // The user can also have cleared it since.
      if (now?.alt_source !== "user" && (!now?.alt_text || isByAi(now))) {
        texts.push([file.id, alt_text]);
      }
    }
    await save();
    for (const [media, text] of texts.filter(([, text]) => text)) {
      await saveAltText(db, media, id, "", text);
    }
  });
}

/** Queues the uploads of the files that are new in `to`, and returns those that it lacks. */
async function changeMedia(db: Db, from: Segment[] | null, to: Segment[] | null) {
  const [before, after] = [mediaOf(from), mediaOf(to)];
  for (const media of after.filter((media) => !before.includes(media))) {
    await queueUpload(db, media);
  }
  return before.filter((media) => !after.includes(media));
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
    alt_source: "none",
    alt_problem: null,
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
async function hasLaterAltText(db: Db, n: number, base: Segment[] | null, images: string[]) {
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

/** Whether a change of any post waits behind the change `n` and says which alt text of the image the user saw. */
async function isNamedLater(db: Db, n: number, image: string) {
  const later = await db.outbox.where("n").above(n).toArray();
  return later.some(({ change }) =>
    change.type === "publish"
      ? publishes(change, new Set([image]))
      : "alt_texts" in change && image in change.alt_texts,
  );
}

/** The change that a new one can still be added to, if there is one. */
async function lastUnsent(db: Db, entity: Entity, row: string) {
  const last = await db.outbox.where("[entity+row]").equals([entity, row]).last();
  return last?.sent ? undefined : last;
}

/** Every change of a post brings it back if it was deleted. That alone is no edit, and neither is the deletion. */
function updatePost(db: Db, id: string, update: (post: Post) => Post) {
  return updateLocal(db, "post", id, (post) => {
    const before = { segments: [], copies: [], ...NO_CHANNELS, ...post, deleted_at: null };
    const after = update(before);
    if (isEqual({ ...after, deleted_at: null }, before)) {
      return after;
    }
    // Until the server says when it got the edit. The clock of this device can be behind.
    const edited_at = Math.max(editedAt(id, before), Math.floor(Date.now() / 1000));
    return { ...after, edited_at };
  });
}

function updateVariant(db: Db, id: string, channel: string, update: (variant: Variant) => Variant) {
  return updatePost(db, id, (post) => {
    const variant = post.variants[channel] ?? { segments: null, settings: {}, reminder: null };
    return { ...post, variants: { ...post.variants, [channel]: update(variant) } };
  });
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
