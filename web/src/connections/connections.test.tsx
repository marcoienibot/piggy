import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test } from "vitest";
import { App } from "../App";
import { channelLike, deliveryLike, receive } from "../publish/testing";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";
import type { Connection, Connections } from "./api";

const connection: Connection = {
  account: "Acme",
  url: null,
  checked_at: 1_700_000_000,
  error: null,
  channels: 1,
};

/** What the server has, and how it answers a request for that. */
let stored: Connections;
let list: () => Response | Promise<Response>;

/** Requests that change something, and the answer to the next one. */
const requests: [string, unknown][] = [];
let answer: () => Response | Promise<Response>;

function openSettings(connections: Connections) {
  stored = connections;
  fetchMock.mockImplementation(async (path, init) => {
    if (init?.method === "GET" || !path.startsWith("/api/connections")) {
      return path === "/api/connections" ? list() : session("signed_in");
    }
    requests.push([`${init.method} ${path}`, init.body && JSON.parse(String(init.body))]);
    const response = await answer();
    if (response.ok) {
      const connection = init.method === "DELETE" ? null : await response.clone().json();
      stored = { ...stored, [path.split("/")[3] ?? ""]: connection };
    }
    return response;
  });
  history.replaceState(null, "", "/settings");
  render(<App />);
}

const panel = async (name: string) => within(await screen.findByRole("region", { name }));

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  requests.length = 0;
  answer = () => Response.json(connection);
  list = () => Response.json(stored);
});
afterEach(closeBrowser);

test("nobody has to connect Buffer or Postiz", async () => {
  openSettings({ buffer: null, postiz: null });
  await screen.findByRole("heading", { name: "Other networks (optional)" });
  for (const name of ["Buffer", "Postiz"]) {
    const shown = await panel(name);
    expect(shown.queryByLabelText("API key")).toBeNull();
    await userEvent.click(shown.getByRole("button", { name: `Connect ${name}` }));
    shown.getByLabelText("API key");
    await userEvent.click(shown.getByRole("button", { name: "Cancel" }));
    expect(shown.queryByLabelText("API key")).toBeNull();
    // The button is gone, and the focus has to stay near.
    expect(document.activeElement?.textContent).toBe(name);
  }
});

test("the focus stays near when the connections are loaded again", async () => {
  openSettings({ buffer: null, postiz: null });
  const load = list;
  list = () => Response.json({ error: "Something went wrong." }, { status: 500 });
  const services = await panel("Other networks (optional)");
  await services.findByText("Something went wrong.");
  list = load;
  await userEvent.click(services.getByRole("button", { name: "Try again" }));
  expect(document.activeElement?.textContent).toBe("Other networks (optional)");
  await services.findByRole("button", { name: "Connect Buffer" });
});

test("connects Buffer, and explains why a key does not work", async () => {
  openSettings({ buffer: null, postiz: null });
  const buffer = await panel("Buffer");
  await userEvent.click(buffer.getByRole("button", { name: "Connect Buffer" }));
  buffer.getByText("posts:write");
  answer = () => Response.json({ error: "Buffer does not know this key." }, { status: 422 });
  await userEvent.type(buffer.getByLabelText("API key"), " wrong ");
  await userEvent.click(buffer.getByRole("button", { name: "Connect" }));
  await buffer.findByText("Buffer does not know this key.");

  answer = () => Response.json(connection);
  await userEvent.click(buffer.getByRole("button", { name: "Connect" }));
  await buffer.findByText("Connected to Acme.");
  expect(buffer.queryByLabelText("API key")).toBeNull();
  expect(requests).toEqual(Array(2).fill(["PUT /api/connections/buffer", { api_key: "wrong" }]));
});

test("only leads to the drafts once Buffer has something to publish to", async () => {
  openSettings({ buffer: null, postiz: connection });
  await act(() => receive("channel", channelLike({ service: "postiz" })));
  const buffer = await panel("Buffer");
  await userEvent.click(buffer.getByRole("button", { name: "Connect Buffer" }));
  await userEvent.type(buffer.getByLabelText("API key"), "key");
  await userEvent.click(buffer.getByRole("button", { name: "Connect" }));
  await buffer.findByText("Connected to Acme.");
  const nextStep = () => screen.queryByText(/^You can choose/);
  expect(nextStep()).toBeNull();
  const id = await act(() => receive("channel", channelLike({ state: "reconnect" })));
  await screen.findByRole("region", { name: "Channels in Buffer and Postiz" });
  expect(nextStep()).toBeNull();

  // A draft can choose it, but nothing goes out before the user resumes it. So this is no promise to publish.
  await act(() => receive("channel", channelLike({ note: "The queue is paused." }), id));
  await buffer.findByText(/^You can choose the channels of Buffer in a draft now\./);
  await userEvent.click(buffer.getByRole("link", { name: "Go to your drafts" }));
  await screen.findByRole("heading", { level: 1, name: "Drafts" });
});

test("replaces the key of Postiz and keeps its address", async () => {
  const postiz = { ...connection, url: "https://postiz.example" };
  openSettings({ buffer: null, postiz });
  const shown = await panel("Postiz");
  await userEvent.click(shown.getByRole("button", { name: "Replace the key" }));
  // The button is gone, and the focus has to stay near.
  expect(document.activeElement?.textContent).toBe("Postiz");
  await userEvent.type(shown.getByLabelText("API key"), "new");
  await userEvent.click(shown.getByRole("button", { name: "Connect" }));
  await shown.findByRole("button", { name: "Replace the key" });
  expect(requests).toEqual([
    ["PUT /api/connections/postiz", { url: "https://postiz.example", api_key: "new" }],
  ]);
});

test("an address of Postiz can be written without https://", async () => {
  openSettings({ buffer: null, postiz: null });
  const shown = await panel("Postiz");
  await userEvent.click(shown.getByRole("button", { name: "Connect Postiz" }));
  await userEvent.type(shown.getByLabelText("Address of Postiz"), "postiz.example.com");
  await userEvent.type(shown.getByLabelText("API key"), "key");
  await userEvent.click(shown.getByRole("button", { name: "Connect" }));
  await shown.findByText("Connected to Acme.");
  expect(requests).toEqual([
    ["PUT /api/connections/postiz", { url: "postiz.example.com", api_key: "key" }],
  ]);
});

test("shows what is wrong with a connection after a test", async () => {
  openSettings({ buffer: connection, postiz: null });
  const buffer = await panel("Buffer");
  answer = () => Response.json({ ...connection, error: "Buffer cannot be reached." });
  await userEvent.click(buffer.getByRole("button", { name: "Test and refresh" }));
  const status = buffer.getByRole("status");
  await expect.poll(() => status.textContent).toMatch(/^Buffer cannot be reached\. Last checked/);
  expect(requests[0]?.[0]).toBe("POST /api/connections/buffer/refresh");
});

test("says what to do if there is nothing to publish to yet", async () => {
  const empty = { ...connection, channels: 0 };
  openSettings({ buffer: empty, postiz: connection });
  const hint =
    "Piggy found no accounts in Buffer that it can publish to. Add one there, then use “Test and refresh”.";
  const buffer = await panel("Buffer");
  buffer.getByText(hint);
  // Its channels are still on their way.
  expect((await panel("Postiz")).queryByText(/^Piggy found no accounts/)).toBeNull();

  const press = () => userEvent.click(buffer.getByRole("button", { name: "Test and refresh" }));
  // Now nobody knows what is there.
  answer = () => Response.json({ ...empty, error: "Buffer cannot be reached." });
  await press();
  await buffer.findByText(/^Buffer cannot be reached/);
  expect(buffer.queryByText(hint)).toBeNull();
  answer = () => Response.json(empty);
  await press();
  await buffer.findByText(hint);
  answer = () => Response.json({ error: "Something went wrong." }, { status: 500 });
  await press();
  await buffer.findByText("Something went wrong.");
  expect(buffer.queryByText(hint)).toBeNull();

  // That was about the old key.
  answer = () => Response.json(empty);
  await userEvent.click(buffer.getByRole("button", { name: "Replace the key" }));
  await userEvent.type(buffer.getByLabelText("API key"), "new");
  await userEvent.click(buffer.getByRole("button", { name: "Connect" }));
  await buffer.findByText(hint);
  expect(buffer.queryByText("Something went wrong.")).toBeNull();
  answer = () => Response.json(connection);
  await press();
  await expect.poll(() => buffer.queryByText(hint)).toBeNull();
});

test("follows what another device connects and removes", async () => {
  openSettings({ buffer: null, postiz: null });
  const buffer = await panel("Buffer");
  buffer.getByRole("button", { name: "Connect Buffer" });
  stored = { buffer: connection, postiz: null };
  const channel = channelLike({});
  const id = await act(() => receive("channel", channel));
  await buffer.findByText("Connected to Acme.");

  stored = { buffer: { ...connection, account: "Acme Inc" }, postiz: null };
  await act(() => receive("channel", { ...channel, name: "Acme Inc" }, id));
  await buffer.findByText("Connected to Acme Inc.");

  stored = { buffer: null, postiz: null };
  await act(() => receive("channel", { ...channel, state: "gone" }, id));
  await buffer.findByRole("button", { name: "Connect Buffer" });
  expect(requests).toEqual([]);
});

test("a login can be given up while the server tries it", async () => {
  openSettings({ buffer: null, postiz: null });
  const buffer = await panel("Buffer");
  await userEvent.click(buffer.getByRole("button", { name: "Connect Buffer" }));
  await userEvent.type(buffer.getByLabelText("API key"), "key");
  answer = () => new Promise(() => {});
  await userEvent.click(buffer.getByRole("button", { name: "Connect" }));
  await buffer.findByText("Trying it…");
  const [, init] = fetchMock.mock.calls.find(([path]) => path === "/api/connections/buffer") ?? [];
  await userEvent.click(buffer.getByRole("button", { name: "Cancel" }));
  expect(init?.signal?.aborted).toBe(true);
  buffer.getByRole("button", { name: "Connect Buffer" });
  expect(document.activeElement?.textContent).toBe("Buffer");
});

test("warns about what is still on its way before a connection is removed", async () => {
  const channel = await receive("channel", channelLike({}));
  await receive("delivery", deliveryLike({ channel, due_at: 4_000_000_000 }));
  openSettings({ buffer: connection, postiz: null });
  const buffer = await panel("Buffer");
  await userEvent.click(buffer.getByRole("button", { name: "Remove" }));
  await buffer.findByText(/^1 post is still on the way there/);
  await userEvent.click(buffer.getByRole("button", { name: "Keep it" }));
  expect(requests).toEqual([]);

  await userEvent.click(buffer.getByRole("button", { name: "Remove" }));
  answer = () => new Response(null, { status: 204 });
  await userEvent.click(buffer.getByRole("button", { name: "Remove Buffer" }));
  await buffer.findByRole("button", { name: "Connect Buffer" });
});

test("nothing else can be done to a connection while the server works on it", async () => {
  openSettings({ buffer: connection, postiz: null });
  const buffer = await panel("Buffer");
  let finish = () => {};
  answer = () =>
    new Promise((resolve) => {
      finish = () => resolve(Response.json(connection));
    });
  const isDisabled = (name: string) =>
    buffer.getByRole<HTMLButtonElement>("button", { name }).disabled;

  await userEvent.click(buffer.getByRole("button", { name: "Test and refresh" }));
  expect(["Replace the key", "Remove"].map(isDisabled)).toEqual([true, true]);
  finish();
  await buffer.findByRole("button", { name: "Test and refresh" });
  expect(["Replace the key", "Remove"].map(isDisabled)).toEqual([false, false]);

  await userEvent.click(buffer.getByRole("button", { name: "Replace the key" }));
  expect(isDisabled("Cancel")).toBe(false);
  await userEvent.type(buffer.getByLabelText("API key"), "new");
  await userEvent.click(buffer.getByRole("button", { name: "Connect" }));
  finish();

  await userEvent.click(await buffer.findByRole("button", { name: "Remove" }));
  expect(isDisabled("Keep it")).toBe(false);
  await userEvent.click(buffer.getByRole("button", { name: "Remove Buffer" }));
  expect(isDisabled("Keep it")).toBe(true);
  finish();
  await buffer.findByRole("button", { name: "Connect Buffer" });
});

test("lists the channels with what is wrong with them", async () => {
  await receive("channel", channelLike({ state: "reconnect" }));
  await receive("channel", channelLike({ platform: "tiktok", note: "The queue is paused." }));
  await receive("channel", channelLike({ platform: "linkedin", state: "gone" }));
  const locked = { platform: "threads", state: "reconnect", note: "It is locked." } as const;
  await receive("channel", channelLike(locked));
  // The other panel has everything about it.
  await receive("channel", channelLike({ service: "direct", platform: "mastodon" }));
  openSettings({ buffer: connection, postiz: null });
  const channels = await panel("Channels in Buffer");
  expect(channels.getAllByText(/^Buffer lost the access to this account/)).toHaveLength(1);
  channels.getByText("The queue is paused.");
  // With this one, connecting it again would not help.
  channels.getByText("It is locked.");
  expect(channels.queryByText("LinkedIn")).toBeNull();
  expect(channels.queryByText("Mastodon")).toBeNull();
});
