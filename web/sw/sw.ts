import { cachedPath } from "./route";
import { isShare, keepShare } from "./share";

declare const self: ServiceWorkerGlobalScope;

// Filled in at build time by the plugin in vite.config.ts.
declare const __PRECACHE__: string[];
declare const __VERSION__: string;

const precached = __PRECACHE__;
const CACHE_PREFIX = "piggy-shell-";
const CACHE = CACHE_PREFIX + __VERSION__;

self.addEventListener("install", (event) => {
  // "reload" skips the HTTP cache, which could still hold files of an older build.
  const requests = precached.map((path) => new Request(path, { cache: "reload" }));
  event.waitUntil(caches.open(CACHE).then((cache) => cache.addAll(requests)));
});

self.addEventListener("activate", (event) => {
  event.waitUntil(deleteOldCaches());
});

self.addEventListener("fetch", (event) => {
  if (isShare(event.request, self.location.origin)) {
    event.respondWith(keepShare(event.request));
    return;
  }
  const path = cachedPath(event.request, self.location.origin, precached);
  if (path) {
    event.respondWith(respond(event.request, path));
  }
});

// Sent when the user accepts an update. Until then the running version stays in charge.
self.addEventListener("message", (event) => {
  if (event.data === "activate") {
    self.skipWaiting();
  }
});

async function deleteOldCaches() {
  // An even newer version is filling its cache. It cleans up when it takes over.
  if (self.registration.installing || self.registration.waiting) {
    return;
  }
  const names = await caches.keys();
  const old = names.filter((name) => name.startsWith(CACHE_PREFIX) && name !== CACHE);
  await Promise.all(old.map((name) => caches.delete(name)));
}

async function respond(request: Request, path: string) {
  const cache = await caches.open(CACHE);
  return (await cache.match(path)) ?? fetch(request);
}
