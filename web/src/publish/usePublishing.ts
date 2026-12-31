import { useLiveQuery } from "dexie-react-hooks";
import { useMemo } from "react";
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
import { hasStopped, isBlocked, needsAttention, type Progress, progressOf } from "./progress";

export async function allDeliveries(db: Db) {
  const rows = (await rowsOf(db, "delivery").toArray()) as Row<"delivery">[];
  return rows.map(view).filter((delivery) => delivery !== null);
}

function waitingFor(db: Db, post: string): Promise<Waiting[]> {
  return db.outbox.where("[entity+row]").equals(["post", post]).toArray();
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

/** The files of a post by id, as far as this browser knows them. */
export function useMediaOf(post: Post): MediaById {
  const ids = [...new Set(mediaOf(segmentsOf(post)))].sort();
  return useLiveQuery(() => loadMediaOf(post), [ids.join()]) ?? NO_MEDIA;
}

export async function loadMediaOf(post: Post, from: Db = db): Promise<MediaById> {
  const media: MediaById = new Map();
  for (const id of new Set(mediaOf(segmentsOf(post)))) {
    const file = view(await getRow(from, "media", id));
    if (file) {
      media.set(id, file);
    }
  }
  return media;
}

const NO_MEDIA: MediaById = new Map();

export interface PostWithProgress {
  row: Row<"post">;
  post: Post;
  progress: Progress[];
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

/** Every post that is not deleted, the newest first. */
export function usePosts(): PostWithProgress[] | undefined {
  return useLiveQuery(async () => {
    const rows = (await rowsOf(db, "post").reverse().toArray()) as Row<"post">[];
    const deliveries = byPost(await allDeliveries(db), ({ post }) => post);
    const waiting = await db.outbox.where("entity").equals("post").toArray();
    return rows.flatMap((row) => {
      const post = view(row);
      if (!post || post.deleted_at) {
        return [];
      }
      const changes = waiting.filter((entry) => entry.row === row.id);
      return [{ row, post, progress: progressOf(deliveries.get(row.id) ?? [], changes) }];
    });
  });
}
