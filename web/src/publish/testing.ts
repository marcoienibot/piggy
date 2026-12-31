import {
  type Channel,
  type Delivery,
  db,
  type Entities,
  type Entity,
  getRow,
  type Row,
  rowsOf,
  view,
  type WireRow,
} from "../sync/db";
import { newId } from "../sync/ids";
import { finishPull, finishPush, takeBatch } from "../sync/outbox";

export const channelLike = (channel: Partial<Channel>): Channel => ({
  service: "buffer",
  platform: "twitter",
  name: "Acme",
  handle: "acme",
  kind: null,
  state: "ready",
  note: null,
  text_limit: null,
  reminders: "never",
  default_reminder: false,
  slots: null,
  boards: null,
  schema: null,
  tools: [],
  defaults: {},
  ...channel,
});

export const deliveryLike = (delivery: Partial<Delivery>): Delivery => ({
  post: newId(),
  channel: newId(),
  request: newId(),
  state: "scheduled",
  requested_at: 0,
  due_at: null,
  published_at: null,
  reminder: false,
  canceling: false,
  error: null,
  retry_at: null,
  check_at: null,
  url: null,
  remote_id: null,
  content: { segments: [], settings: {} },
  ...delivery,
});

/** A row arrives from the server. */
export async function receive<E extends Entity>(entity: E, data: Entities[E], id = newerId()) {
  const row = { entity, id, seq: Date.now(), data } as WireRow;
  await finishPull(db, { since: 0 }, { rows: [row], seq: 0 });
  return id;
}

let newest = 0;
/** Sorts after those before it, also if they are from the same millisecond. */
function newerId() {
  newest = Math.max(newest + 1, Date.now());
  return newId(newest);
}

/** The server takes over all posts as they are here. */
export async function sendAll() {
  const batch = await takeBatch(db, 100);
  const posts = (await rowsOf(db, "post").toArray()) as Row<"post">[];
  const rows = posts.map((row) => ({ ...row, seq: row.seq + 1, data: view(row) }) as WireRow);
  await finishPush(db, { results: batch.map(({ id }) => ({ id, error: null })), rows });
}

export async function storedPost(id: string) {
  return view(await getRow(db, "post", id));
}
