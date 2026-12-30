import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test } from "vitest";
import { App } from "../App";
import { channelLike, deliveryLike, receive } from "../publish/testing";
import { now } from "../publish/time";
import { newId } from "../sync/ids";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";
import type { Account } from "./api";

const BAKERY = channelLike({
  service: "direct",
  platform: "mastodon",
  name: "The Bakery",
  handle: "bakery@example.social",
});

const account: Account = {
  channel: newId(),
  network: "mastodon",
  server: "https://example.social/",
  checked_at: 1_700_000_000,
  error: null,
};

/** Requests that change something, and the answer to the next one. */
const requests: [string, unknown][] = [];
let answer: () => Response | Promise<Response>;

function openSettings(accounts: Account[]) {
  fetchMock.mockImplementation(async (path, init) => {
    if (path === "/api/connections") {
      return Response.json({ buffer: null, postiz: null });
    }
    if (!path.startsWith("/api/accounts")) {
      return session("signed_in");
    }
    if (init.method === "GET") {
      return Response.json(accounts);
    }
    requests.push([`${init.method} ${path}`, init.body && JSON.parse(String(init.body))]);
    return answer();
  });
  history.replaceState(null, "", "/settings");
  render(<App />);
}

const panel = async (name: string) => within(await screen.findByRole("region", { name }));

/** The settings with the account of the bakery. */
async function openBakery(known = account) {
  await receive("channel", BAKERY, known.channel);
  openSettings([known]);
  return panel("Mastodon (The Bakery)");
}

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  requests.length = 0;
  answer = () => Response.json(account);
});
afterEach(closeBrowser);

test("adds an account, and explains why a token does not work", async () => {
  openSettings([]);
  const accounts = await panel("Accounts");
  await userEvent.click(await accounts.findByRole("button", { name: "Add an account" }));
  // The form can be far below the button that was there.
  expect(document.activeElement).toBe(accounts.getByRole("heading", { name: "Add an account" }));
  expect(accounts.getByRole<HTMLInputElement>("radio", { name: "Mastodon" }).checked).toBe(true);
  accounts.getByText("write:statuses");
  expect(accounts.queryByRole("link", { name: "Open that page" })).toBeNull();
  await userEvent.type(accounts.getByLabelText("Address of your server"), "example.social");
  // Now Piggy knows where the page is that the steps talk about.
  expect(accounts.getByRole("link", { name: "Open that page" }).getAttribute("href")).toBe(
    "https://example.social/settings/applications/new",
  );
  const token = accounts.getByLabelText("Access token");
  answer = () => Response.json({ error: "Mastodon does not accept this." }, { status: 422 });
  await userEvent.type(token, " wrong ");
  await userEvent.click(accounts.getByRole("button", { name: "Connect" }));
  await accounts.findByText("Mastodon does not accept this.");

  answer = () => Response.json(account);
  await userEvent.clear(token);
  await userEvent.type(token, "right");
  await userEvent.click(accounts.getByRole("button", { name: "Connect" }));
  await accounts.findByText("Connected to example.social.");
  expect(accounts.queryByLabelText("Access token")).toBeNull();
  expect(document.activeElement).toBe(accounts.getByRole("heading", { name: "Mastodon" }));
  const login = { network: "mastodon", server: "example.social" };
  expect(requests).toEqual([
    ["POST /api/accounts", { ...login, token: "wrong" }],
    ["POST /api/accounts", { ...login, token: "right" }],
  ]);

  // Sync brings its name.
  await act(() => receive("channel", BAKERY, account.channel));
  await panel("Mastodon (The Bakery)");
});

test("the network cannot be changed while the server tries the login", async () => {
  openSettings([]);
  const accounts = await panel("Accounts");
  await userEvent.click(await accounts.findByRole("button", { name: "Add an account" }));
  await userEvent.type(accounts.getByLabelText("Address of your server"), "example.social");
  await userEvent.type(accounts.getByLabelText("Access token"), "token");
  let finish = (_: Response) => {};
  answer = () => new Promise((resolve) => (finish = resolve));
  await userEvent.click(accounts.getByRole("button", { name: "Connect" }));
  const network = accounts.getByRole<HTMLInputElement>("radio", { name: "Mastodon" });
  expect(network.matches(":disabled")).toBe(true);
  finish(Response.json({ error: "It does not work." }, { status: 422 }));
  await accounts.findByText("It does not work.");
  expect(network.matches(":disabled")).toBe(false);

  await userEvent.click(accounts.getByRole("button", { name: "Cancel" }));
  expect(document.activeElement).toBe(accounts.getByRole("button", { name: "Add an account" }));
});

test("shows whose account it is, where, and whether it works", async () => {
  const shown = await openBakery();
  shown.getByText("The Bakery · @bakery@example.social");
  shown.getByText("Connected to example.social.");
  shown.getByText(/^It works\. Last checked .*2023/);

  answer = () => Response.json({ ...account, error: "Mastodon cannot be reached." });
  await userEvent.click(shown.getByRole("button", { name: "Test and refresh" }));
  await shown.findByText(/^Mastodon cannot be reached\. Last checked/);
  expect(requests).toEqual([[`POST /api/accounts/${account.channel}/refresh`, undefined]]);
});

test("shows at once that a token stopped working while Piggy published", async () => {
  const shown = await openBakery();
  const note = "Mastodon does not accept the access token any more.";
  await act(() => receive("channel", { ...BAKERY, state: "reconnect", note }, account.channel));
  await shown.findByText(/^Mastodon does not accept the access token any more\. Last checked/);
});

test("replaces a token, and says so if it is for another account", async () => {
  const shown = await openBakery();
  await userEvent.click(shown.getByRole("button", { name: "Replace the token" }));
  expect(document.activeElement?.textContent).toContain("The Bakery");
  const server = shown.getByLabelText<HTMLInputElement>("Address of your server");
  expect(server.value).toBe("https://example.social/");
  await userEvent.type(shown.getByLabelText("Access token"), "new");
  const other = { ...account, channel: newId() };
  answer = () => Response.json(other);
  await userEvent.click(shown.getByRole("button", { name: "Connect" }));
  await shown.findByText(
    "This token is for another account, which is connected now, too. Mastodon (The Bakery) still has the old one.",
  );
  await panel("Mastodon");

  answer = () => Response.json(account);
  await userEvent.click(shown.getByRole("button", { name: "Connect" }));
  await shown.findByRole("button", { name: "Replace the token" });
  const login = { network: "mastodon", server: "https://example.social/", token: "new" };
  expect(requests).toEqual(Array(2).fill(["POST /api/accounts", login]));
});

test("warns about the posts that wait for an account before it is removed", async () => {
  const { channel } = account;
  const later = { channel, state: "pending", due_at: now() + 7200 } as const;
  await receive("delivery", deliveryLike(later));
  await receive("delivery", deliveryLike({ ...later, state: "published" }));
  const row = await receive("delivery", deliveryLike({ ...later, channel: newId() }));
  const shown = await openBakery();
  await userEvent.click(shown.getByRole("button", { name: "Remove" }));
  await shown.findByText(
    "1 post waits in Piggy for this account. It does not go out unless you add the account again before its time.",
  );
  await act(() => receive("delivery", deliveryLike(later), row));
  await shown.findByText(/^2 posts wait in Piggy for this account\. They do not go out unless/);
  await userEvent.click(shown.getByRole("button", { name: "Keep it" }));
  expect(requests).toEqual([]);

  await userEvent.click(shown.getByRole("button", { name: "Remove" }));
  answer = () => new Response(null, { status: 204 });
  await userEvent.click(shown.getByRole("button", { name: "Remove Mastodon (The Bakery)" }));
  await expect.poll(() => document.activeElement?.textContent).toBe("Accounts");
  expect(screen.queryByRole("region", { name: "Mastodon (The Bakery)" })).toBeNull();
  expect(requests).toEqual([[`DELETE /api/accounts/${channel}`, undefined]]);
});
