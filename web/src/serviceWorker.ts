/** Registers the service worker and calls `onUpdate` when a new version is ready to take over. */
export async function registerServiceWorker(onUpdate: () => void) {
  // The development server has no service worker, and browsers offer none over plain HTTP.
  if (!import.meta.env.PROD || !("serviceWorker" in navigator)) {
    return;
  }
  const registration = await navigator.serviceWorker.register("/sw.js");

  const watch = (worker: ServiceWorker | null) => {
    worker?.addEventListener("statechange", () => {
      // Without an active worker this is the first install, not an update.
      if (worker.state === "installed" && registration.active) {
        onUpdate();
      }
    });
  };
  if (registration.waiting) {
    onUpdate();
  }
  watch(registration.installing);
  registration.addEventListener("updatefound", () => watch(registration.installing));

  // An installed app can stay open for days without a page load, which is when browsers check.
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") {
      registration.update().catch(() => {});
    }
  });
}

export async function reloadIntoUpdate() {
  const registration = await navigator.serviceWorker.getRegistration();
  const waiting = registration?.waiting;
  if (!waiting) {
    // Another tab already switched to the new version.
    location.reload();
    return;
  }
  waiting.addEventListener("statechange", () => {
    if (waiting.state === "activated") {
      location.reload();
    }
  });
  waiting.postMessage("activate");
}
