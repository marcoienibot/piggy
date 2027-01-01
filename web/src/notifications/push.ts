import { call } from "../api";

const PATH = "/api/notifications";
const BLOCKED =
  "This browser blocks notifications from Piggy. Allow them for this site in the settings of the browser, and then turn them on here.";

export function isSupported() {
  return "serviceWorker" in navigator && "PushManager" in window && "Notification" in window;
}

/** On an iPhone or iPad, only an app on the Home Screen can have notifications. Other browsers do not know the word. */
export function needsHomeScreen() {
  return (navigator as { standalone?: boolean }).standalone === false;
}

/** What the user has to change before they can turn them on. */
export function obstacle() {
  return Notification.permission === "denied" ? BLOCKED : "";
}

export async function isTurnedOn() {
  return Notification.permission === "granted" && Boolean(await subscription());
}

/** Call this right after a press of a button, because browsers do not ask the user at another time. */
export async function turnOn() {
  const permission = await Notification.requestPermission();
  if (permission !== "granted") {
    throw new Error(
      obstacle() || "Nothing is turned on, because you did not allow it when the browser asked.",
    );
  }
  await alone(async () => {
    const { key } = await status();
    try {
      await subscribe(key);
    } catch (error) {
      await unsubscribe();
      throw error;
    }
  });
}

export async function turnOff() {
  await alone(async () => {
    await unsubscribe();
    // Without an answer, Piggy notices with its next message that nobody wants it.
    await call("DELETE", PATH).catch(() => {});
  });
}

/** For a browser that has signed out. Piggy knows that already. */
export async function endNotifications() {
  if (!isSupported()) {
    return;
  }
  await alone(unsubscribe);
  const registration = await navigator.serviceWorker.getRegistration();
  // Those that are still on the screen show the beginning of a post.
  for (const notification of (await registration?.getNotifications()) ?? []) {
    notification.close();
  }
}

/** The browser can change its address at any time, and another sign-in starts without one. */
export async function renewNotifications() {
  if (!isSupported() || !(await subscription())) {
    return;
  }
  await alone(async () => {
    const { key, endpoint } = await status();
    const known = await subscription();
    if (known && known.endpoint !== endpoint) {
      await subscribe(key);
    }
  });
}

/** One after the other, also in several tabs. Otherwise one that is late could turn them on again. */
function alone(work: () => Promise<void>) {
  return navigator.locks.request("piggy-notifications", work);
}

/** The key of this Piggy, and the address that it has of this browser. */
async function status() {
  return (await call("GET", PATH)) as { key: string; endpoint: string | null };
}

async function subscription() {
  const registration = await navigator.serviceWorker.getRegistration();
  return registration?.pushManager.getSubscription();
}

async function unsubscribe() {
  await (await subscription())?.unsubscribe();
}

async function subscribe(applicationServerKey: string) {
  if (!(await navigator.serviceWorker.getRegistration())) {
    throw new Error("Piggy is not ready for this yet. Reload the page and try again.");
  }
  const { pushManager } = await navigator.serviceWorker.ready;
  const create = () => pushManager.subscribe({ userVisibleOnly: true, applicationServerKey });
  const created = await create()
    .catch(async (error) => {
      const old = await pushManager.getSubscription();
      if (!old) {
        throw error;
      }
      // It is for another key, from before Piggy was set up again.
      await old.unsubscribe();
      return create();
    })
    .catch((error) => {
      throw new Error(
        `The browser could not set up notifications. Check your connection and try again. (${error.message})`,
      );
    });
  await call("PUT", PATH, created);
}
