import { useLiveQuery } from "dexie-react-hooks";
import {
  type Db,
  type Delivery,
  db,
  getRow,
  POSTING_TIMES,
  type Times,
  view,
  type Waiting,
} from "../sync/db";
import { nextFree, takenBy } from "./nextFree";
import { isOpen, progressOf } from "./progress";
import { now, useNow } from "./time";
import { allDeliveries, byPost } from "./usePublishing";

async function loadTimes(db: Db): Promise<Times> {
  return view(await getRow(db, "posting_times", POSTING_TIMES))?.times ?? {};
}

/** `undefined` while loading. */
export function usePostingTimes() {
  return useLiveQuery(() => loadTimes(db));
}

/** The deliveries that can still be in the way, also if their time has passed: they can be about to get another one. */
async function loadScheduled(db: Db) {
  return (await allDeliveries(db)).filter(isOpen);
}

/** What the server does not know yet about when posts go out. */
async function loadRequests(db: Db) {
  const waiting = await db.outbox.where("entity").equals("post").toArray();
  const types = ["publish", "reschedule", "unschedule"];
  return waiting.filter(({ change }) => types.includes(change.type));
}

/** `post` can have the time that it has already. Without it, all posts are in the way. */
function find(post: string | undefined, times: Times, scheduled: Delivery[], requests: Waiting[]) {
  if (Object.keys(times).length === 0) {
    return undefined;
  }
  // Grouped once, because there can be many posts.
  const deliveries = byPost(scheduled, ({ post }) => post);
  const waiting = byPost(requests, ({ row }) => row);
  const others = new Set([...deliveries.keys(), ...waiting.keys()]);
  if (post) {
    others.delete(post);
  }
  const progress = [...others].flatMap((other) =>
    progressOf(deliveries.get(other) ?? [], waiting.get(other) ?? []),
  );
  return nextFree(times, takenBy(progress), now());
}

/** The next posting time that no other post than `post` has, in Unix seconds. `undefined` while loading. */
export function useNextFree(post?: string) {
  // Separate queries, because the outbox changes with every keystroke, and there can be many deliveries.
  const times = usePostingTimes();
  const scheduled = useLiveQuery(() => loadScheduled(db));
  const requests = useLiveQuery(() => loadRequests(db));
  // It can pass while the page is open.
  useNow();
  return (
    times &&
    scheduled &&
    requests && {
      hasTimes: Object.keys(times).length > 0,
      due: find(post, times, scheduled, requests),
    }
  );
}

/** What `useNextFree` returns, also if the page does not show it yet. */
export function loadNextFree(db: Db, post?: string) {
  return db.transaction("r", db.rows, db.outbox, async () =>
    find(post, await loadTimes(db), await loadScheduled(db), await loadRequests(db)),
  );
}
