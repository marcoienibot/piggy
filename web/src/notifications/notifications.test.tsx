import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { channelLike, receive } from "../publish/testing";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";

/** What the browser does and what the server gets, in this order. */
let events: string[];
/** What the browser says when it asks the user. */
let answer: NotificationPermission;
/** The address that the server has of this browser. */
let known: string | null;
/** The address that the browser has now, and the key that it is for. */
let subscribed: { endpoint: string; key: string } | null;
/** The push service of the browser does not answer. */
let isDown: boolean;
let putStatus: number;
/** Piggy cannot be reached. */
let offline: boolean;
/** The notifications on the screen. */
let shown: { close: () => void }[];
const worker = new EventTarget();

const pushManager = {
  async getSubscription() {
    if (!subscribed) {
      return null;
    }
    const { endpoint, key } = subscribed;
    return {
      endpoint,
      options: { applicationServerKey: new Uint8Array(Buffer.from(key, "base64url")).buffer },
      toJSON: () => ({ endpoint }),
      async unsubscribe() {
        events.push("unsubscribe");
        if (isDown) {
          throw new DOMException("The push service does not answer.", "AbortError");
        }
        subscribed = null;
      },
    };
  },
  async subscribe({ applicationServerKey: key }: { applicationServerKey: string }) {
    if (isDown) {
      throw new DOMException("The push service does not answer.", "AbortError");
    }
    if (subscribed && subscribed.key !== key) {
      throw new DOMException("There is one for another key.", "InvalidStateError");
    }
    subscribed ??= { endpoint: "https://push.example/new", key };
    return pushManager.getSubscription();
  },
};

/** With every letter that base64 has for URLs only, and without the end that it has elsewhere. */
const KEY = Buffer.from([4, 251, 255, 190]).toString("base64url");

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  events = [];
  answer = "granted";
  known = null;
  subscribed = null;
  isDown = false;
  putStatus = 204;
  offline = false;
  shown = [];
  const registration = { pushManager, getNotifications: async () => shown };
  const serviceWorker = Object.assign(worker, {
    getRegistration: async () => registration,
    ready: Promise.resolve(registration),
  });
  Object.defineProperty(navigator, "serviceWorker", { value: serviceWorker, configurable: true });
  vi.stubGlobal("PushManager", class {});
  vi.stubGlobal("Notification", {
    permission: "default",
    async requestPermission() {
      events.push("ask");
      Object.assign(Notification, { permission: answer });
      return answer;
    },
  });
  fetchMock.mockImplementation(async (path, init) => {
    if (offline) {
      throw new TypeError("Failed to fetch");
    }
    if (path === "/api/notifications") {
      events.push([init.method, init.body].filter(Boolean).join(" "));
      if (init.method === "GET") {
        return Response.json({ key: KEY, endpoint: known });
      }
      return init.method === "PUT" && putStatus !== 204
        ? Response.json({ error: "No." }, { status: putStatus })
        : new Response(null, { status: 204 });
    }
    if (path === "/api/session" && init.method === "DELETE") {
      return new Response(null, { status: 204 });
    }
    return path === "/api/connections"
      ? Response.json({ buffer: null, postiz: null })
      : path === "/api/tokens"
        ? Response.json([])
        : session("signed_in");
  });
});

afterEach(async () => {
  await closeBrowser();
  Reflect.deleteProperty(navigator, "serviceWorker");
  Reflect.deleteProperty(navigator, "standalone");
  vi.unstubAllGlobals();
});

function open(path = "/settings/general") {
  history.replaceState(null, "", path);
  render(<App />);
}

/** As the browser is after somebody has turned them on. */
function turnedOn(key = KEY) {
  Object.assign(Notification, { permission: "granted" });
  subscribed = { endpoint: "https://push.example/old", key };
}

const ON = "Turn on notifications";
const OFF = "Turn off notifications";
const button = (name: string) => screen.findByRole("button", { name });
const PUT = 'PUT {"endpoint":"https://push.example/new"}';

test("turns notifications on and off again", async () => {
  open();
  await userEvent.click(await button(ON));
  expect(document.activeElement).toBe(await button(OFF));
  await screen.findByText("Notifications are on in this browser.");
  // Browsers only ask right after the press.
  expect(events).toEqual(["ask", "GET", PUT]);

  events = [];
  await userEvent.click(await button(OFF));
  expect(document.activeElement).toBe(await button(ON));
  expect(screen.queryByText("Notifications are on in this browser.")).toBeNull();
  expect(events).toEqual(["unsubscribe", "DELETE"]);
});

test.each([
  ["denied", /^This browser blocks notifications from Piggy\. Allow them/],
  ["default", /^Nothing is turned on, because you did not allow it/],
] as const)("says so when the user answers %s", async (permission, text) => {
  answer = permission;
  open();
  await userEvent.click(await button(ON));
  const problem = await screen.findByText(text);
  expect(problem.getAttribute("role")).toBe("alert");
  await button(ON);
  expect(events).toEqual(["ask"]);
});

test("says so before the user tries if the browser blocks them", async () => {
  Object.assign(Notification, { permission: "denied" });
  open();
  await screen.findByText(/^This browser blocks notifications from Piggy/);
});

test("does not keep half of it when the server says no", async () => {
  putStatus = 422;
  open();
  await userEvent.click(await button(ON));
  await screen.findByText("No.");
  await button(ON);
  expect(events).toEqual(["ask", "GET", PUT, "unsubscribe"]);
});

test.each([
  [undefined, "This browser cannot do that."],
  [false, /^On an iPhone or iPad, this only works in the app: tap Share/],
])("says where it does not work (standalone: %s)", async (standalone, text) => {
  Reflect.deleteProperty(window, "PushManager");
  if (standalone !== undefined) {
    Object.defineProperty(navigator, "standalone", { value: standalone, configurable: true });
  }
  open();
  await screen.findByText(text);
  expect(screen.queryByRole("button", { name: ON })).toBeNull();
});

test("says that it learns late from other services", async () => {
  await receive("channel", channelLike({ service: "direct" }));
  open();
  await button(ON);
  expect(screen.queryByText(/through Buffer or Postiz/)).toBeNull();
  await act(() => receive("channel", channelLike({ service: "buffer" })));
  await screen.findByText(/through Buffer or Postiz/);
});

test.each([
  ["nothing", "knows it", "https://push.example/old", []],
  ["its address", "forgot it", null, ['PUT {"endpoint":"https://push.example/old"}']],
])("sends %s at the start if the server %s", async (_, __, endpoint, sent) => {
  turnedOn();
  known = endpoint;
  open("/drafts");
  await vi.waitFor(() => expect(events).toEqual(["GET", ...sent]));
});

test("keeps an address that works while the push service is down", async () => {
  turnedOn();
  isDown = true;
  open("/drafts");
  // After another sign-in, the server does not know it.
  await vi.waitFor(() =>
    expect(events).toEqual(["GET", 'PUT {"endpoint":"https://push.example/old"}']),
  );
  expect(subscribed?.endpoint).toBe("https://push.example/old");
});

test("says so when the push service is down", async () => {
  isDown = true;
  open();
  await userEvent.click(await button(ON));
  await screen.findByText(/^The browser could not set up notifications\. .* \(The push service/);
  await button(ON);
});

test("starts again when Piggy has another key", async () => {
  turnedOn("b2xk");
  open("/drafts");
  await vi.waitFor(() => expect(events).toEqual(["GET", "unsubscribe", PUT]));
  expect(subscribed?.key).toBe(KEY);
});

test("the settings say that they are off when the browser lost them", async () => {
  // The server has another key since.
  turnedOn("b2xk");
  isDown = true;
  open();
  const problem = await screen.findByText(
    /^The browser could not set up .* \(The push service does not answer\.\)$/,
  );
  expect(problem.getAttribute("role")).toBe("alert");
  await userEvent.click(await button(ON));
  await vi.waitFor(() => expect(events.filter((event) => event === "unsubscribe")).toHaveLength(4));
  expect(problem.textContent).toMatch(/^The browser could not set up/);

  isDown = false;
  await userEvent.click(await button(ON));
  await button(OFF);
  expect(problem.textContent).toBe("");
  expect(subscribed?.key).toBe(KEY);
});

test("the settings say that they are off when the server does not take them", async () => {
  turnedOn();
  putStatus = 422;
  open();
  await screen.findByText("No.");
  await button(ON);
  expect(screen.queryByText("Notifications are on in this browser.")).toBeNull();
});

test("the settings say what the browser knows while Piggy is offline", async () => {
  turnedOn();
  offline = true;
  open();
  await screen.findAllByText(/^Offline/);
  const state = await screen.findByText("Notifications are on in this browser.");
  expect(state.parentElement?.querySelector("[role=alert]")?.textContent).toBe("");

  // Now Piggy can say that it does not take them.
  offline = false;
  putStatus = 422;
  await act(() => window.dispatchEvent(new Event("online")));
  await screen.findByText("No.");
  await button(ON);
});

test("asks the server nothing when they are off", async () => {
  open();
  await button(ON);
  expect(events).toEqual([]);
});

test("ends them when the user signs out", async () => {
  turnedOn();
  known = "https://push.example/old";
  const late = vi.fn();
  const close = vi.fn(() => {
    // Another one arrives before the browser has ended them.
    shown = [{ close: late }];
  });
  shown = [{ close }];
  open();
  await userEvent.click(await button("Sign out"));
  await screen.findByRole("heading", { level: 1, name: "Sign in" });
  await vi.waitFor(() => expect(late).toHaveBeenCalled());
  expect(close).toHaveBeenCalledOnce();
  expect(subscribed).toBeNull();
});

test("takes notifications from the screen also if the browser cannot end them", async () => {
  turnedOn();
  known = "https://push.example/old";
  isDown = true;
  vi.spyOn(console, "error").mockImplementation(() => {});
  const close = vi.fn();
  shown = [{ close }];
  open();
  await userEvent.click(await button("Sign out"));
  await screen.findByRole("heading", { level: 1, name: "Sign in" });
  await vi.waitFor(() => expect(close).toHaveBeenCalled());
});

test("ends them also if the browser does not say what is on the screen", async () => {
  turnedOn();
  const registration =
    (await navigator.serviceWorker.getRegistration()) as ServiceWorkerRegistration;
  vi.spyOn(registration, "getNotifications").mockRejectedValueOnce(new Error("Broken"));
  vi.spyOn(console, "error").mockImplementation(() => {});
  open();
  await userEvent.click(await button("Sign out"));
  await vi.waitFor(() => expect(subscribed).toBeNull());
});

test("a tap on a notification opens its page in the window that is open", async () => {
  open("/drafts");
  await screen.findByRole("heading", { level: 1, name: "Drafts" });
  const before = history.length;
  const tap = (data: unknown) =>
    act(() => worker.dispatchEvent(new MessageEvent("message", { data })));
  await tap({ open: "/settings" });
  await screen.findByRole("heading", { level: 1, name: "Settings: Accounts" });
  await tap({ open: "/settings" });
  await tap("something else");
  expect(location.pathname).toBe("/settings");
  // One step back leads to where the user was.
  expect(history.length).toBe(before + 1);
});
