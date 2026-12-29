import { Dexie, type EntityTable, type Table } from "dexie";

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
  deleted_at: number | null;
}

export interface Media {
  mime: string;
  size: number;
  width: number | null;
  height: number | null;
  alt_text: string;
}

/** Everything that syncs, by its name on the wire. */
export interface Entities {
  post: Post;
  media: Media;
}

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
  /** Copies that the server may have lost. */
  add_copies: Copy[];
  drop_copies: string[];
}

export interface DeletePost {
  type: "delete_post";
  post: string;
  segments: Segment[];
  /** The alt texts that the user saw, by image. */
  alt_texts: Record<string, string>;
  /** The ids of the conflict copies that the user saw. */
  copies: string[];
}

export interface SaveAltText {
  type: "save_alt_text";
  media: string;
  post: string;
  base: string;
  text: string;
}

/** Not a mutation: it tells the engine to send the file in `blobs`. */
export interface Upload {
  type: "upload";
  name: string;
}

export type Mutation = { id: string } & (SavePost | DeletePost | SaveAltText);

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
  return row?.local ?? row?.server ?? null;
}

export async function getRow<E extends Entity>(db: Db, entity: E, id: string) {
  return (await db.rows.get([entity, id])) as Row<E> | undefined;
}

export function rowsOf<E extends Entity>(db: Db, entity: E) {
  return db.rows.where("[entity+id]").between([entity, Dexie.minKey], [entity, Dexie.maxKey]);
}

export function emptyRow<E extends Entity>(entity: E, id: string): Row<E> {
  return { entity, id, seq: 0, version: 0, server: null, local: null };
}

/** The time keeps versions growing even if a row was removed and comes back. */
export async function putRow(db: Db, row: Row) {
  row.version = Math.max(row.version + 1, Date.now());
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
