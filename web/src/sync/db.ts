import { Dexie, type EntityTable, type Table } from "dexie";
import { createdAt } from "./ids";

/** One post of a thread. A draft with a single segment is a normal post. */
export interface Segment {
  id: string;
  text: string;
  media_ids: string[];
}

/** Text that lost against a change made on another device. `of` is a segment or an image. */
export interface Copy {
  id: string;
  of: string;
  text: string;
}

export interface Post {
  segments: Segment[];
  copies: Copy[];
  /** In Unix seconds, by the clock of the server. See `editedAt`. */
  edited_at?: number | null;
  deleted_at: number | null;
  /** The channels it is for, in the order in which the user added them. */
  channels: string[];
  /** What is different on a channel, by channel. It stays when the channel is deselected. */
  variants: Record<string, Variant>;
  /** The first agent that worked on it, by the name of its token. Nothing if only the user did. */
  origin?: string | null;
}

export interface Variant {
  /** `null`: the same as the post. The segments have ids of their own. */
  segments: Segment[] | null;
  settings: Settings;
  /** `null`: whatever is usual for the channel. */
  reminder: boolean | null;
}

/** What a channel has besides its text. */
export type Choices = Pick<Variant, "settings" | "reminder">;

/** As the service expects them. The form reads and writes them by path. */
export type Settings = Record<string, unknown>;

export interface Media {
  mime: string;
  size: number;
  width: number | null;
  height: number | null;
  alt_text: string;
  /** Who wrote the alt text. `pending` while the AI is writing it. */
  alt_source: "none" | "pending" | "ai" | "user";
  /** Why the AI wrote none. */
  alt_problem: string | null;
}

/** What the user changed about an AI button. Without a default and without a name, there is no button. */
export interface ActionChanges {
  label?: string;
  prompt?: string;
  /** Like `claude/sonnet`, or empty for the one from the settings. */
  model?: string;
  position?: number;
  removed?: boolean;
}

/** What the user changed. */
export interface AiSettings {
  /** Like `claude/sonnet`, or empty for the one that the server picks. */
  model?: string;
  describe_images?: boolean;
}

/** By the time on the clock, like `09:00`: the weekdays, from 1 for Monday to 7 for Sunday. */
export type Times = Record<string, number[]>;

/** When the user usually posts, on the clock of whichever device they use. */
export interface PostingTimes {
  times: Times;
}

/** Who publishes a post. `direct` is Piggy itself. */
export type Service = "buffer" | "postiz" | "direct";

/** An account that Buffer, Postiz or Piggy itself publishes to. Only the server writes it. See docs/SYNC.md. */
export interface Channel {
  service: Service;
  /** The name that the service has for the platform, such as `twitter`. */
  platform: string;
  name: string;
  /** Without "@". */
  handle: string | null;
  kind: string | null;
  state: "ready" | "reconnect" | "gone";
  note: string | null;
  text_limit: number | null;
  /** Whether the service can remind the user to publish instead of publishing. */
  reminders: "never" | "choice" | "always";
  default_reminder: boolean;
  /** How many posts can be scheduled at the same time. */
  slots: { limit: number; used: number } | null;
  boards: { id: string; name: string }[] | null;
  /** The JSON schema of the settings, from Postiz. */
  schema: object | null;
  /** What Postiz or the network can look up for the settings, such as the boards. */
  tools: Tool[];
  /** The settings of the last post that went to this channel. */
  defaults: Settings;
}

export interface Tool {
  name: string;
  description: string;
  params: { key: string; description: string }[];
}

/** Somebody in the address book. */
export interface Person {
  name: string;
  /** What to write instead of the name, by network: a handle, or other words. */
  texts: Record<string, string>;
}

/** Accounts that belong together. */
export interface Group {
  name: string;
  /** The ids of its channels, also of those that are gone: they come back with the same id. */
  channels: string[];
}

/** What became of a post on one channel. Only the server writes it. See docs/SYNC.md. */
export interface Delivery {
  post: string;
  channel: string;
  /** The id of the `publish` or `reschedule` that it is about. */
  request: string;
  state: "pending" | "submitting" | "scheduled" | "published" | "failed" | "unknown" | "canceled";
  /** All times are Unix seconds. */
  requested_at: number;
  /** `null`: at once. */
  due_at: number | null;
  published_at: number | null;
  /** The service only reminds the user. */
  reminder: boolean;
  /** The user takes it back, and the service has not confirmed it yet. */
  canceling: boolean;
  error: string | null;
  /** When the service accepts requests again. */
  retry_at: number | null;
  /** When Piggy asks the service about it, or sends it itself. */
  check_at: number | null;
  url: string | null;
  /** The post at the service. It is only here so that a server that lost it can get it back. */
  remote_id: string | null;
  /** The same goes for the posts of a thread that Piggy publishes itself. */
  parts?: string[];
  /** And for what a network recognizes the post by. Missing if no server has answered the `publish`. */
  key?: string | null;
  /** And for the draft at a network that becomes the post. `url` is where the user finds it. */
  draft?: { id: string; url: string | null; content?: Content | null } | null;
  /** And for an earlier attempt that may have arrived. */
  doubt?: object | null;
  /** Exactly what went to the service. */
  content: Content;
  texts_with_names?: TextsWithNames;
}

export interface Content {
  segments: { id: string; text: string; media: { id: string; alt_text: string }[] }[];
  settings: Settings;
}

/** The texts of a `Content` as the user wrote them, if there are names from the address book in them. */
type TextsWithNames = string[] | null;

/** Everything that syncs, by its name on the wire. */
export interface Entities {
  post: Post;
  media: Media;
  channel: Channel;
  delivery: Delivery;
  ai_action: ActionChanges;
  /** Only one row, with the id `AI_SETTINGS`. */
  ai_settings: AiSettings;
  /** Only one row, with the id `POSTING_TIMES`. */
  posting_times: PostingTimes;
  person: Person;
  group: Group;
}

export const AI_SETTINGS = "00000000-0000-0000-0000-000000000000";
/** Not the same, because the outbox often names a row by its id alone. */
export const POSTING_TIMES = "00000000-0000-0000-0000-000000000001";

export type Entity = keyof Entities;

/** A row as the server sends it. See docs/SYNC.md. */
export interface WireRow<E extends Entity = Entity> {
  entity: E;
  id: string;
  seq: number;
  data: Entities[E] | null;
}

export interface Row<E extends Entity = Entity> {
  entity: E;
  id: string;
  /** Of `server`. */
  seq: number;
  /** Grows with every write, so that an open editor can tell which of two versions is newer. */
  version: number;
  /** The last version of a post that brought something else than what this browser had. */
  news?: number;
  server: Entities[E] | null;
  /** Set while the outbox has changes of this row. */
  local: Entities[E] | null;
}

export interface SavePost {
  type: "save_post";
  post: string;
  base: Segment[];
  segments: Segment[];
  /** What the user saw as the alt texts of the images that the edit removes, by image. */
  alt_texts: Record<string, string>;
  /** Copies that the server may have lost, or that the user brings back. */
  add_copies: Copy[];
  drop_copies: string[];
  /** What the server may have lost. */
  origin?: string | null;
}

export interface DeletePost {
  type: "delete_post";
  post: string;
  segments: Segment[];
  /** The alt texts that the user saw, by image. */
  alt_texts: Record<string, string>;
  /** The ids of the conflict copies that the user saw. */
  copies: string[];
  /** The texts of single channels that the user saw, by channel. */
  variants: Record<string, Segment[]>;
}

export interface SaveAltText {
  type: "save_alt_text";
  media: string;
  post: string;
  base: string;
  text: string;
  /** The AI wrote it, and the server may have lost it. */
  by_ai?: boolean;
}

export interface SaveAiAction extends ActionChanges {
  type: "save_ai_action";
  action: string;
}

/** Makes a default button what it was, and removes another one. */
export interface ResetAiAction {
  type: "reset_ai_action";
  action: string;
}

export interface SaveAiSettings extends AiSettings {
  type: "save_ai_settings";
}

/** Names only what the user changed, so that two devices can change different days. */
export interface SavePostingTimes {
  type: "save_posting_times";
  add: Times;
  remove: Times;
}

/** Only what changes. */
export interface PersonChanges {
  name?: string;
  /** `null` removes a text. */
  texts?: Record<string, string | null>;
  /** Everything is here, so that this can add them. Somebody who was removed in the meantime does not come back otherwise. */
  is_new?: boolean;
}

export interface SavePerson extends PersonChanges {
  type: "save_person";
  person: string;
}

export interface DeletePerson {
  type: "delete_person";
  person: string;
}

/** Only what changes. */
export interface GroupChanges {
  name?: string;
  add?: string[];
  remove?: string[];
  /** As in `PersonChanges`. */
  is_new?: boolean;
}

export interface SaveGroup extends GroupChanges {
  type: "save_group";
  group: string;
}

export interface DeleteGroup {
  type: "delete_group";
  group: string;
}

export interface SaveChannels {
  type: "save_channels";
  post: string;
  add: string[];
  remove: string[];
}

export interface SaveVariant {
  type: "save_variant";
  post: string;
  channel: string;
  /** `null`: the channel had the text of the post. */
  base: Segment[] | null;
  /** `null`: it gets the text of the post again. */
  segments: Segment[] | null;
  /** As in `SavePost`. */
  alt_texts: Record<string, string>;
}

export interface SaveSettings {
  type: "save_settings";
  post: string;
  channel: string;
  /** `null` removes a setting. */
  settings: Settings;
  reminder?: boolean | null;
}

/** Publishes exactly this. If the server has something else by now, it asks the user again. */
export interface Publish {
  type: "publish";
  post: string;
  /** Unix seconds. `null`: at once. */
  at: number | null;
  /** When the user pressed the button, in milliseconds. */
  requested_at: number;
  deliveries: (Content & {
    channel: string;
    texts_with_names?: TextsWithNames;
    reminder: boolean;
  })[];
}

/** Names a delivery as the user saw it. Another device can have published the post again since then. */
export interface Asked {
  channel: string;
  /** As in `Delivery`. */
  request: string;
}

export interface Named extends Asked {
  /** If `request` is a new time that has no answer yet, the requests from before it. The server may have refused it. */
  earlier?: string[];
}

export interface Unschedule {
  type: "unschedule";
  post: string;
  deliveries: Named[];
}

/** Gives a post that Piggy keeps another time. What goes out stays the same. */
export interface Reschedule {
  type: "reschedule";
  post: string;
  /** As in `Publish`. */
  at: number | null;
  /** As in `Publish`. */
  requested_at: number;
  deliveries: Named[];
}

/** The user looked at the platform, because the service could not tell, or published the post there by hand. */
export interface ResolveDelivery extends Named {
  type: "resolve_delivery";
  post: string;
  published: boolean;
  /** Where it is, if the user says so. */
  url?: string;
  /** As in `Publish`. Older versions did not say it. */
  requested_at?: number;
}

/** Tells a server that lost it what was published, so that nothing is published twice. */
export interface RestoreDelivery {
  type: "restore_delivery";
  delivery: { id: string } & Delivery;
}

/** Not a mutation: it tells the engine to send the file in `blobs`. */
export interface Upload {
  type: "upload";
  name: string;
}

/** What the user can do to a post. */
export type PostChange =
  | SavePost
  | DeletePost
  | SaveAltText
  | SaveChannels
  | SaveVariant
  | SaveSettings
  | Publish
  | Unschedule
  | Reschedule
  | ResolveDelivery;

export type AiChange = SaveAiAction | ResetAiAction | SaveAiSettings;

export type PersonChange = SavePerson | DeletePerson;

export type GroupChange = SaveGroup | DeleteGroup;

export type Mutation = { id: string } & (
  | PostChange
  | RestoreDelivery
  | AiChange
  | SavePostingTimes
  | PersonChange
  | GroupChange
);

export interface Waiting {
  n: number;
  entity: Entity;
  row: string;
  change: Mutation | ({ id: string } & Upload);
  /** The server may have it already, so it must not be edited any more. */
  sent: boolean;
}

/** A file that the user added, or an image that came from the server and has no name. */
export interface StoredFile {
  id: string;
  blob: Blob;
  name?: string;
}

/** A change that the server did not take over completely. */
export interface Failure {
  id: string;
  error: string;
  change: Waiting["change"];
}

export class Db extends Dexie {
  /** All entities, also those that only a newer version of the app knows. */
  rows!: Table<Row, [Entity, string]>;
  outbox!: EntityTable<Waiting, "n">;
  blobs!: EntityTable<StoredFile, "id">;
  failures!: EntityTable<Failure, "id">;
  meta!: EntityTable<{ key: string; value: unknown }, "key">;

  /** `onReplaced` runs when another tab signs out or brings a newer version of the database. */
  constructor(name: string, onReplaced: () => void) {
    super(name);
    // Changes from an older version of the app can wait in the outbox. An upgrade must keep them.
    this.version(1).stores({
      rows: "[entity+id]",
      outbox: "++n, &change.id, [entity+row]",
      blobs: "id",
      failures: "id",
      meta: "key",
    });
    this.on("versionchange", () => {
      // Without this, a late write from here could bring back what a sign-out removed.
      this.close();
      onReplaced();
      // Dexie would open the database again at the next use.
      return false;
    });
  }
}

export const db = new Db("piggy", () => location.reload());

/** What the user sees of a row. */
export function view<E extends Entity>(row: Row<E> | null | undefined): Entities[E] | null {
  const data = row?.local ?? row?.server ?? null;
  return data && row?.entity === "post" ? { ...NO_CHANNELS, ...data } : data;
}

/** Posts from before there were channels do not have these. */
export const NO_CHANNELS: Pick<Post, "channels" | "variants"> = { channels: [], variants: {} };

export async function getRow<E extends Entity>(db: Db, entity: E, id: string) {
  return (await db.rows.get([entity, id])) as Row<E> | undefined;
}

export function rowsOf<E extends Entity>(db: Db, entity: E) {
  return db.rows.where("[entity+id]").between([entity, Dexie.minKey], [entity, Dexie.maxKey]);
}

/** Those with a name, in the order of the names. What was removed has none until the server has forgotten it. */
export async function loadNamed<E extends "person" | "group">(db: Db, entity: E) {
  const rows = (await rowsOf(db, entity).toArray()) as Row<E>[];
  const named = rows.flatMap((row) => {
    const data = view(row);
    return data?.name ? [{ id: row.id, ...data }] : [];
  });
  return named.sort((a, b) => a.name.localeCompare(b.name));
}

/** When the user or an agent last changed something in a post, in Unix seconds. */
export function editedAt(id: string, { edited_at }: Post) {
  // Nobody knows it if that was before Piggy kept it.
  return edited_at ?? Math.floor(createdAt(id).getTime() / 1000);
}

/** The server still has a text of the AI, or can get it again. So it is not worth much here. */
export function isByAi({ alt_source, alt_text }: Media) {
  return alt_source === "ai" || (alt_source === "pending" && alt_text !== "");
}

export function emptyRow<E extends Entity>(entity: E, id: string): Row<E> {
  return { entity, id, seq: 0, version: 0, server: null, local: null };
}

/** The time keeps versions growing even if a row was removed and comes back. */
export async function putRow(db: Db, row: Row, isNews = false) {
  row.version = Math.max(row.version + 1, Date.now());
  if (isNews) {
    row.news = row.version;
  }
  await db.rows.put(row);
  return row.version;
}

/** Names every change that only this browser has: the row of one that waits, the id of a refused one. */
export async function unsavedChanges(db: Db): Promise<string[]> {
  const waiting = await db.outbox.toArray();
  const failures = await db.failures.toArray();
  return [...waiting.map(({ row }) => row), ...failures.map(({ id }) => id)];
}

/**
 * Removes everything Piggy stored in this browser. Returns false, and removes nothing, if that would
 * also lose changes that are not in `expected`.
 */
export async function wipe(db: Db, expected: string[]): Promise<boolean> {
  const isWiped = await db.transaction("rw", db.tables, async () => {
    if ((await unsavedChanges(db)).some((id) => !expected.includes(id))) {
      return false;
    }
    await Promise.all(db.tables.map((table) => table.clear()));
    return true;
  });
  if (!isWiped) {
    return false;
  }
  // A tab that the system froze cannot let go of the database. It is empty by now, so do not wait.
  await Promise.race([
    db.delete({ disableAutoOpen: false }),
    new Promise((resolve) => setTimeout(resolve, 2_000)),
  ]);
  return true;
}
