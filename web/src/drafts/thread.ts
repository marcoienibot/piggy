import { type Db, getRow, type Post, type Segment, view } from "../sync/db";
import { newId } from "../sync/ids";
import { savePost, saveVariant } from "../sync/mutations";
import { firstSegment, isSame } from "../sync/segments";

/** What the editor of a channel shows while the channel has no text of its own. */
const borrowed = new WeakSet<Segment[]>();

/** The text of a post, or of one channel of it. The post can be a new one, with only an id. */
export function threadOf(id: string, post: Post | null, channel: string | null): Segment[] {
  const own = channel ? post?.variants[channel]?.segments : post?.segments;
  if (own?.length) {
    return own;
  }
  if (!channel) {
    return [firstSegment(id)];
  }
  const segments = post?.segments ?? [];
  const copy = segments.map((segment) => ({ ...segment, id: ownId(channel, segment.id) }));
  borrowed.add(copy);
  return copy;
}

/** The first change in the editor of a channel gives the channel a text of its own. */
export function saveThread(
  db: Db,
  id: string,
  channel: string | null,
  from: Segment[],
  to: Segment[],
  dropCopies: string[],
) {
  return channel
    ? saveVariant(db, id, channel, borrowed.has(from) ? null : from, to, dropCopies)
    : savePost(db, id, from, to, dropCopies);
}

/** For when no editor is open. */
export function changeThread(
  db: Db,
  id: string,
  channel: string | null,
  change: (segments: Segment[]) => Segment[],
) {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    const now = threadOf(id, view(await getRow(db, "post", id)), channel);
    const to = change(now);
    if (!isSame(now, to)) {
      await saveThread(db, id, channel, now, to, []);
    }
  });
}

export function blankSegment(): Segment {
  return { id: newId(), text: "", media_ids: [] };
}

const ownIds = new Map<string, string>();

/** The same one every time, so that a field keeps the focus when the text of the post changes. */
function ownId(channel: string, segment: string) {
  const key = `${channel}/${segment}`;
  const id = ownIds.get(key) ?? newId();
  ownIds.set(key, id);
  return id;
}
