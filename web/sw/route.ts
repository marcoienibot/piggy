/** Answered by the server only, so its responses can never come from the cache. */
const SERVER_PATH = /^\/api(\/|$)/;

/** The cached path that answers a request, or null to leave the request alone. */
export function cachedPath(
  request: Pick<Request, "method" | "mode" | "url">,
  origin: string,
  precached: readonly string[],
): string | null {
  const url = new URL(request.url);
  if (request.method !== "GET" || url.origin !== origin || SERVER_PATH.test(url.pathname)) {
    return null;
  }
  if (precached.includes(url.pathname)) {
    return url.pathname;
  }
  return request.mode === "navigate" ? "/" : null;
}
