import { useLiveQuery } from "dexie-react-hooks";
import { useMemo, useRef } from "react";
import {
  type Db,
  type Delivery,
  db,
  getRow,
  type Post,
  type Row,
  rowsOf,
  view,
  type Waiting,
} from "../sync/db";
import { mediaOf, segmentsOf } from "../sync/segments";
import type { MediaById } from "./content";
import {
  hasStopped,
  isBlocked,
  isLive,
  needsAttention,
  type Progress,
  progressOf,
} from "./progress";
import { latestFirst, latestOf } from "./useWhen";

export function allDeliveries(db: Db) {
  return deliveriesOf(rowsOf(db, "delivery"));
}

async function deliveriesOf(found: ReturnType<typeof rowsOf>) {
  const rows = (await found.toArray()) as Row<"delivery">[];
  return rows.map(view).filter((delivery) => delivery !== null);
}

function waitingFor(db: Db, post: string): Promise<Waiting[]> {
  return db.outbox.where("[entity+row]").equals(["post", post]).toArray();
}

/** What became of one post. Nothing can change between the two reads. */
export function loadProgress(post: string): Promise<Progress[]> {
  return db.transaction("r", db.rows, db.outbox, async () => {
    const waiting = await waitingFor(db, post);
    const deliveries = await allDeliveries(db);
    return progressOf(
      deliveries.filter((delivery) => delivery.post === post),
      waiting,
    );
  });
}

/** What became of one post, by channel. */
export function useProgress(post: string): Progress[] | undefined {
  // Two queries, because the outbox changes with every keystroke, and there can be many deliveries.
  const deliveries = useLiveQuery(async () => {
    // The menu asks on every page, and most of them are not about one post.
    const all = post ? await allDeliveries(db) : [];
    return all.filter((delivery) => delivery.post === post);
  }, [post]);
  const waiting = useLiveQuery(() => waitingFor(db, post), [post]);
  return useMemo(
    () => deliveries && waiting && progressOf(deliveries, waiting),
    [deliveries, waiting],
  );
}

/**
 * The channels that have each of the last posts or are about to get it, without `post` itself. Drafts do not count: the user
 * may not be done with them, and an agent can choose channels too.
 */
function loadLastPosts(post: string): Promise<string[][]> {
  return db.transaction("r", db.rows, db.outbox, async () => {
    // There can be thousands, and every draft waits for this. The ids sort by when the user asked for the first time.
    const newest = await deliveriesOf(rowsOf(db, "delivery").reverse().limit(100));
    const deliveries = byPost(newest, ({ post }) => post);
    const requests = await db.outbox.where("entity").equals("post").toArray();
    const waiting = byPost(requests, ({ row }) => row);
    const others = new Set([...deliveries.keys(), ...waiting.keys()]);
    others.delete(post);
    const posts = [...others].flatMap((other) => {
      const progress = progressOf(deliveries.get(other) ?? [], waiting.get(other) ?? []);
      const live = progress.filter((one) => isLive(one) && !one.canceling);
      const latest = latestOf(live);
      return latest ? [{ latest, channels: live.map(({ channel }) => channel) }] : [];
    });
    posts.sort((a, b) => latestFirst(a.latest, b.latest));
    return posts.map(({ channels }) => channels);
  });
}

/** The channels of the last posts when the page opened, the newest one first. Undefined while loading. */
export function useLastPosts(post: string): string[][] | undefined {
  const posts = useRef<string[][]>(undefined);
  // The outbox changes with every keystroke, so this reads nothing any more once it has an answer.
  return useLiveQuery(async () => (posts.current ??= await loadLastPosts(post)), [post]);
}

/** The files of a post by id, as far as this browser knows them. */
export function useMediaOf(post: Post | null): MediaById {
  return useFiles(mediaOf(segmentsOf(post)));
}

export function useFiles(all: string[]): MediaById {
  const ids = [...new Set(all)].sort();
  return useLiveQuery(() => loadFiles(ids), [ids.join()]) ?? NO_MEDIA;
}

export function loadMediaOf(post: Post, from?: Db): Promise<MediaById> {
  return loadFiles(mediaOf(segmentsOf(post)), from);
}

async function loadFiles(ids: string[], from: Db = db): Promise<MediaById> {
  // One query for all of them, because a list can ask for many.
  const rows = await from.rows.bulkGet([...new Set(ids)].map((id) => ["media", id]));
  return new Map(
    rows.flatMap((row) => {
      const file = view(row as Row<"media"> | undefined);
      return row && file ? [[row.id, file]] : [];
    }),
  );
}

const NO_MEDIA: MediaById = new Map();

export interface PostWithProgress {
  row: Row<"post">;
  post: Post;
  progress: Progress[];
  /** The files of all posts without text, because a list calls these after them. */
  media: MediaById;
}

/** How many posts need the user before anything happens. */
export function useAttentionCount(): number {
  const count = useLiveQuery(async () => {
    const channels = (await rowsOf(db, "channel").toArray()) as Row<"channel">[];
    const known = new Map(channels.map((row) => [row.id, view(row)]));
    const cannotGoOut = (one: Progress | Delivery) => {
      const channel = known.get(one.channel);
      return Boolean(channel && isBlocked(one, channel) && !one.canceling);
    };
    const troubled = (await allDeliveries(db)).filter(
      (delivery) =>
        ["failed", "unknown"].includes(delivery.state) ||
        hasStopped(delivery) ||
        cannotGoOut(delivery),
    );
    const posts = [...new Set(troubled.map(({ post }) => post))];
    const isTroubled = await Promise.all(
      posts.map(async (id) => {
        const post = view(await getRow(db, "post", id));
        const progress = progressOf(
          troubled.filter((delivery) => delivery.post === id),
          await waitingFor(db, id),
        );
        return (
          post &&
          !post.deleted_at &&
          progress.some((one) => needsAttention(one, post) || cannotGoOut(one))
        );
      }),
    );
    return isTroubled.filter(Boolean).length;
  });
  return count ?? 0;
}

export function byPost<T>(list: T[], postOf: (item: T) => string) {
  const posts = new Map<string, T[]>();
  for (const item of list) {
    posts.set(postOf(item), [...(posts.get(postOf(item)) ?? []), item]);
  }
  return posts;
}

/** Those that are next to no text, in the post and in what goes out. */
function filesWithoutText({ post, progress }: Omit<PostWithProgress, "media">) {
  const sent = progress.flatMap(({ content }) => content.segments);
  return [
    ...mediaOf(segmentsOf(post).filter(({ text }) => !text.trim())),
    ...sent.flatMap(({ text, media }) => (text.trim() ? [] : media.map(({ id }) => id))),
  ];
}

/** Every post that is not deleted, the newest first. */
export function usePosts(): PostWithProgress[] | undefined {
  return useLiveQuery(async () => {
    const rows = (await rowsOf(db, "post").reverse().toArray()) as Row<"post">[];
    const deliveries = byPost(await allDeliveries(db), ({ post }) => post);
    const waiting = await db.outbox.where("entity").equals("post").toArray();
    const posts = rows.flatMap((row) => {
      const post = view(row);
      if (!post || post.deleted_at) {
        return [];
      }
      const changes = waiting.filter((entry) => entry.row === row.id);
      return [{ row, post, progress: progressOf(deliveries.get(row.id) ?? [], changes) }];
    });
    const media = await loadFiles(posts.flatMap(filesWithoutText));
    return posts.map((entry) => ({ ...entry, media }));
  });
}
