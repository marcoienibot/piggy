import { createdAt } from "../sync/ids";
import { readForm } from "./form";

/** What the service worker kept of the shares that are no drafts yet. See sw/share.ts. */
const CACHE = "piggy-shares";
/** Ends the address of the mark that the user saw the page of a share. */
const SEEN = "&seen";
/** How long a share waits for the user to sign in. */
const MAX_AGE_MS = 7 * 24 * 60 * 60_000;
/** How long it waits for its page, which a phone can close and open again. */
const MAX_UNSEEN_MS = 60 * 60_000;

const addressOf = (id: string) => `${location.origin}/share?id=${id}`;

/**
 * The ids of the shares that wait and that the user saw, the oldest one first. Another website can send one and go on
 * before its page shows, so the others get no draft. What is too old goes away.
 */
export async function keptShares(): Promise<string[]> {
  const waiting: string[] = [];
  try {
    // Browsers have no caches over plain HTTP. Nothing was kept there.
    const cache = await globalThis.caches?.open(CACHE);
    const kept = new Set(((await cache?.keys()) ?? []).map(({ url }) => url));
    for (const id of new Set([...kept].map((url) => new URL(url).searchParams.get("id") ?? ""))) {
      const isSeen = kept.has(addressOf(id) + SEEN);
      const isOld = Date.now() - createdAt(id).getTime() > (isSeen ? MAX_AGE_MS : MAX_UNSEEN_MS);
      // The page of a share can have been open for longer.
      if (isOld && addressOf(id) !== location.href) {
        await forgetShare(id);
      } else if (isSeen && kept.has(addressOf(id))) {
        waiting.push(id);
      }
    }
  } catch (error) {
    // Some browsers refuse caches in a private window.
    console.error(error);
  }
  return waiting.sort();
}

/** From now on, it becomes a draft also if this page closes before that. */
export async function markSeen(id: string) {
  const cache = await globalThis.caches?.open(CACHE);
  if (await cache?.match(addressOf(id))) {
    await cache?.put(addressOf(id) + SEEN, new Response());
  }
}

/** Returns an empty form if it is gone. */
export async function readShare(id: string): Promise<FormData> {
  const kept = await globalThis.caches?.match(addressOf(id), { cacheName: CACHE });
  return kept
    ? readForm(await kept.blob(), kept.headers.get("Content-Type") ?? "")
    : new FormData();
}

export async function forgetShare(id: string) {
  const cache = await globalThis.caches?.open(CACHE);
  await cache?.delete(addressOf(id));
  await cache?.delete(addressOf(id) + SEEN);
}

export async function forgetAllShares() {
  // Some browsers refuse caches, and then there is nothing in them.
  if (await globalThis.caches?.has(CACHE).catch(() => false)) {
    await caches.delete(CACHE);
  }
}
