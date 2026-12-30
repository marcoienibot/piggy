import { render, screen, within } from "@testing-library/react";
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
};

/** Requests other than those for the page itself, and the answer to the next one. */
const requests: [string, unknown][] = [];
let answer: () => Response | Promise<Response>;

function openSettings(connections: Connections) {
  fetchMock.mockImplementation(async (path, init) => {
    if (init?.method === "GET" || !path.startsWith("/api/connections")) {
      return path === "/api/connections" ? Response.json(connections) : session("signed_in");
    }
    requests.push([`${init.method} ${path}`, init.body && JSON.parse(String(init.body))]);
    return answer();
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
  expect(isDisabled("Cancel")).toBe(true);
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
