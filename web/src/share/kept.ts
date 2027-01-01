import { createdAt } from "../sync/ids";
import { readForm } from "./form";

/** What the service worker kept of the shares that are no drafts yet. See sw/share.ts. */
const CACHE = "piggy-shares";
/** How long a share waits for the user to sign in. */
const MAX_AGE_MS = 7 * 24 * 60 * 60_000;

const addressOf = (id: string) => `${location.origin}/share?id=${id}`;

/** The ids of the shares that wait, the oldest one first. Those that are too old go away. */
export async function keptShares(): Promise<string[]> {
  // Browsers have no caches over plain HTTP, and some refuse them in a private window. Nothing was kept there.
  const cache = await globalThis.caches?.open(CACHE).catch(() => undefined);
  const waiting: string[] = [];
  for (const { url } of (await cache?.keys()) ?? []) {
    const id = new URL(url).searchParams.get("id") ?? "";
    if (Date.now() - createdAt(id).getTime() > MAX_AGE_MS) {
      await forgetShare(id);
    } else {
      waiting.push(id);
    }
  }
  return waiting.sort();
}

export async function readShare(id: string): Promise<FormData | undefined> {
  const kept = await globalThis.caches?.match(addressOf(id), { cacheName: CACHE });
  return kept && readForm(await kept.blob(), kept.headers.get("Content-Type") ?? "");
}

export async function forgetShare(id: string) {
  await (await caches.open(CACHE)).delete(addressOf(id));
}
