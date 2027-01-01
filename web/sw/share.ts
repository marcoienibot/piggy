/** The same as in src/share/kept.ts. This file imports nothing from there, because sw.js has to be a single file. */
const CACHE = "piggy-shares";
const SEEN = "&seen";
/** More pages than this do not load at the same time. */
const MAX_UNSEEN = 3;

/** What another app sends when the user chooses Piggy in the share menu. See `share_target` in the manifest. */
export function isShare({ method, url }: Pick<Request, "method" | "url">, origin: string) {
  const address = new URL(url);
  return method === "POST" && address.origin === origin && address.pathname === "/share";
}

/**
 * Keeps what came in, and opens the page that makes a draft of it. Nothing looks at it here: another website can send
 * the same, and nobody may be signed in.
 */
export async function keepShare(request: Request): Promise<Response> {
  const address = new URL(`/share?id=${newId()}`, request.url).href;
  try {
    // Not the stream of the body: Chrome never finishes storing a large one.
    const body = await request.blob();
    const headers = { "Content-Type": request.headers.get("Content-Type") ?? "" };
    const cache = await caches.open(CACHE);
    await cache.put(address, new Response(body, { headers }));
    // Another website can send any number that nobody gets to see, also at the same time. Only the last ones stay.
    const kept = (await cache.keys()).map(({ url }) => url).sort();
    const unseen = kept.filter((url) => !url.endsWith(SEEN) && !kept.includes(url + SEEN));
    await Promise.all(unseen.slice(0, -MAX_UNSEEN).map((url) => cache.delete(url)));
  } catch (error) {
    // For example, there is no space left. The page finds nothing, and says so.
    console.error(error);
  }
  return Response.redirect(address, 303);
}

/** A UUIDv7, like all ids. It becomes the id of the draft, so that one share can only make one. */
function newId() {
  const time = Date.now().toString(16).padStart(12, "0");
  return `${time.slice(0, 8)}-${time.slice(8)}-7${crypto.randomUUID().slice(15)}`;
}
