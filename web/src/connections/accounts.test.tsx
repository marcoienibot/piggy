import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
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

/** What the server has, and how it answers a request for that. */
let stored: Account[];
let list: () => Response | Promise<Response>;

/** Requests that change something, and the answer to the next one. */
const requests: [string, unknown][] = [];
let answer: () => Response | Promise<Response>;

function openSettings(known: Account[], path = "/settings") {
  stored = known;
  fetchMock.mockImplementation(async (path, init) => {
    if (path === "/api/connections") {
      return Response.json({ buffer: null, postiz: null });
    }
    if (!path.startsWith("/api/accounts")) {
      return session("signed_in");
    }
    if (init.method === "GET") {
      return list();
    }
    requests.push([`${init.method} ${path}`, init.body && JSON.parse(String(init.body))]);
    return answer();
  });
  history.replaceState(null, "", path);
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
  list = () => Response.json(stored);
});
afterEach(closeBrowser);

test("adds an account, and explains why a token does not work", async () => {
  openSettings([]);
  const accounts = await panel("Accounts");
  const add = await accounts.findByRole("button", { name: "Add account" });
  const others = /^X, LinkedIn, Instagram and some others are further down/;
  expect(accounts.queryByText(others)).toBeNull();
  await userEvent.click(add);
  accounts.getByText(others);
  // The form can be far below the button that was there.
  expect(document.activeElement).toBe(accounts.getByRole("heading", { name: "Add account" }));
  expect(accounts.getByRole<HTMLInputElement>("radio", { name: "Mastodon" }).checked).toBe(true);
  accounts.getByText("write:statuses");
  expect(accounts.queryByRole("link", { name: "Open that page" })).toBeNull();
  await userEvent.type(accounts.getByLabelText("Address of your server"), "example.social");
  // Now Piggy knows where the page is that the steps talk about.
  expect(accounts.getByRole("link", { name: "Open that page" }).getAttribute("href")).toBe(
    "https://example.social/settings/applications/new",
  );
  const server = accounts.getByLabelText("Address of your server");
  await userEvent.clear(server);
  await userEvent.type(server, " @acme@example.social");
  expect(accounts.getByRole("link", { name: "Open that page" }).getAttribute("href")).toBe(
    "https://example.social/settings/applications/new",
  );
  await userEvent.clear(server);
  await userEvent.type(server, "example.social");
  const token = accounts.getByLabelText("Access token");
  answer = () => Response.json({ error: "Mastodon does not accept this." }, { status: 422 });
  await userEvent.type(token, " wrong ");
  await userEvent.click(accounts.getByRole("button", { name: "Connect" }));
  await accounts.findByText("Mastodon does not accept this.");

  answer = () => Response.json(account);
  stored = [account];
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

/** Adds the account of the bakery in the form. */
async function addBakery() {
  const accounts = await panel("Accounts");
  await userEvent.click(await accounts.findByRole("button", { name: "Add account" }));
  await userEvent.type(accounts.getByLabelText("Address of your server"), "example.social");
  await userEvent.type(accounts.getByLabelText("Access token"), "right");
  stored = [account];
  await userEvent.click(accounts.getByRole("button", { name: "Connect" }));
  await accounts.findByText("Connected to example.social.");
}

const nextStep = () => screen.queryByText(/^You can choose/);

test("after connecting an account, a link leads back to the draft that needed it", async () => {
  const draft = `/drafts/${newId()}?at=4000000000`;
  openSettings([], draft);
  const hint = await screen.findByText(/^To publish this, add an account/);
  await userEvent.click(within(hint).getByRole("link", { name: "settings" }));
  // Also after a look at the other settings.
  await userEvent.click(screen.getByRole("link", { name: "General" }));
  await userEvent.click(screen.getByRole("link", { name: "Accounts" }));
  await addBakery();
  // The draft could not offer it yet.
  expect(nextStep()).toBeNull();
  await act(() => receive("channel", BAKERY, account.channel));
  await vi.waitFor(() =>
    expect(nextStep()?.textContent).toMatch(/^You can choose Mastodon in a draft now\./),
  );
  expect(location.pathname).toBe("/settings");
  const heading = screen.getByRole("heading", { name: /The Bakery/ });
  expect(document.activeElement).toBe(heading);
  await userEvent.click(screen.getByRole("link", { name: "Back to draft" }));
  await screen.findByRole("checkbox", { name: "Mastodon The Bakery" });
  expect(location.pathname + location.search).toBe(draft);
});

test("only an account that was just connected and works leads to the drafts", async () => {
  await openBakery();
  expect(nextStep()).toBeNull();
  // The same one again only gets the new token.
  await addBakery();
  expect(nextStep()).toBeNull();

  cleanup();
  openSettings([]);
  await addBakery();
  const link = await screen.findByRole("link", { name: "Go to drafts" });
  expect(link.getAttribute("href")).toBe("/drafts");
  const broken = { ...account, error: "The token is not valid any more." };
  answer = () => Response.json(broken);
  stored = [broken];
  await userEvent.click(screen.getByRole("button", { name: "Refresh" }));
  await screen.findByText(/^The token is not valid any more/);
  expect(nextStep()).toBeNull();
});

test("adds an account on Bluesky with an app password", async () => {
  openSettings([]);
  const accounts = await panel("Accounts");
  accounts.getByText(
    /^Piggy publishes to your accounts on Mastodon, Bluesky, Telegram, Discord, Dev\.to and WordPress by itself/,
  );
  await userEvent.click(await accounts.findByRole("button", { name: "Add account" }));
  await userEvent.click(accounts.getByRole("radio", { name: "Bluesky" }));
  expect(accounts.queryByLabelText("Access token")).toBeNull();
  expect(accounts.getByRole("link", { name: "Open that page" }).getAttribute("href")).toBe(
    "https://bsky.app/settings/app-passwords",
  );
  accounts.getByText(/Never enter the password of your account here/);
  await userEvent.type(accounts.getByLabelText("Handle"), "@bakery.example");
  const password = accounts.getByLabelText<HTMLInputElement>("App password");
  expect(password.type).toBe("password");
  await userEvent.type(password, "abcd-efgh-ijkl-mnop");
  const { channel, checked_at, error } = account;
  const bakery = { channel, network: "bluesky", handle: "bakery.example", checked_at, error };
  answer = () => Response.json(bakery);
  stored = [bakery];
  await userEvent.click(accounts.getByRole("button", { name: "Connect" }));
  // The user never chose a server, so none is shown.
  await accounts.findByText("Connected.");
  const login = { handle: "@bakery.example", password: "abcd-efgh-ijkl-mnop" };
  expect(requests).toEqual([["POST /api/accounts", { network: "bluesky", ...login }]]);

  await userEvent.click(accounts.getByRole("button", { name: "Replace app password" }));
  expect(accounts.getByLabelText<HTMLInputElement>("Handle").value).toBe("bakery.example");
  expect(accounts.getByLabelText<HTMLInputElement>("App password").value).toBe("");
});

const NEWS = channelLike({
  service: "direct",
  platform: "telegram",
  name: "Acme News",
  handle: "acmenews",
});

const chat: Account = {
  channel: newId(),
  network: "telegram",
  bot: "acme_bot",
  chat: "-1001234567890",
  checked_at: 1_700_000_000,
  error: null,
};

test("finds the channels and groups of a bot on Telegram", async () => {
  openSettings([]);
  const accounts = await panel("Accounts");
  await userEvent.click(await accounts.findByRole("button", { name: "Add account" }));
  await userEvent.click(accounts.getByRole("radio", { name: "Telegram" }));
  accounts.getByRole("link", { name: "@BotFather" });
  accounts.getByText(/^Enter the @username of the channel or group/);
  const find = () => userEvent.click(accounts.getByRole("button", { name: "Find it" }));
  answer = () => Response.json({ error: "Enter the token of the bot." }, { status: 422 });
  await find();
  await accounts.findByText("Enter the token of the bot.");

  await userEvent.type(accounts.getByLabelText("Token of the bot"), "123:secret");
  const found = (chats: object[], is_all = true) => Response.json({ chats, is_all });
  answer = () => found([]);
  await find();
  await accounts.findByText(/^Telegram says nothing about a channel or group of this bot/);
  expect(accounts.queryByText("Enter the token of the bot.")).toBeNull();

  const group = { chat: "-4567", name: "The Team", handle: null, is_channel: false };
  const news = { chat: "-1001234567890", name: "Acme News", handle: "acmenews", is_channel: true };
  answer = () => found([group, news]);
  await find();
  await accounts.findByText("Found 2.");
  await userEvent.click(await accounts.findByRole("radio", { name: "The Team private group" }));
  const field = accounts.getByLabelText<HTMLInputElement>("Channel or group");
  expect(field.value).toBe("-4567");
  await userEvent.click(accounts.getByRole("radio", { name: "Acme News channel @acmenews" }));
  expect(field.value).toBe("-1001234567890");
  answer = () => Response.json(chat);
  stored = [chat];
  await userEvent.click(accounts.getByRole("button", { name: "Connect" }));
  await accounts.findByText("Connected to the bot @acme_bot.");
  const search = "POST /api/accounts/telegram/chats";
  const login = { network: "telegram", token: "123:secret", chat: "-1001234567890" };
  expect(requests).toEqual([
    [search, { token: "" }],
    [search, { token: "123:secret" }],
    [search, { token: "123:secret" }],
    ["POST /api/accounts", login],
  ]);
});

test("what was found on Telegram can be told apart, can be incomplete, and is for one bot", async () => {
  openSettings([]);
  const accounts = await panel("Accounts");
  await userEvent.click(await accounts.findByRole("button", { name: "Add account" }));
  await userEvent.click(accounts.getByRole("radio", { name: "Telegram" }));
  const token = accounts.getByLabelText("Token of the bot");
  await userEvent.type(token, "123:secret");
  const group = { name: "The Team", handle: null, is_channel: false };
  const chats = [
    { ...group, chat: "-1" },
    { ...group, chat: "-2" },
  ];
  answer = () => Response.json({ chats, is_all: false });
  await userEvent.click(accounts.getByRole("button", { name: "Find it" }));
  const status = await accounts.findByText(/^Found 2\. Telegram only tells about the first 100/);
  expect(status.textContent).toContain("enter the link to one of its posts");
  expect(status.role).toBe("status");
  await userEvent.click(accounts.getByRole("radio", { name: "The Team private group -2" }));
  accounts.getByRole("radio", { name: "The Team private group -1" });
  const field = accounts.getByLabelText<HTMLInputElement>("Channel or group");
  await userEvent.type(field, "0");
  expect(accounts.queryAllByRole("radio", { name: /^The Team/ })).toHaveLength(2);

  await userEvent.type(token, "s");
  expect(accounts.queryAllByRole("radio", { name: /^The Team/ })).toEqual([]);
  expect(accounts.queryByText(/^Found/)).toBeNull();
  expect(field.value).toBe("-20");
});

test("a new token for a chat does not need the chat again", async () => {
  await receive("channel", NEWS, chat.channel);
  openSettings([chat]);
  const shown = await panel("Telegram (Acme News)");
  await userEvent.click(shown.getByRole("button", { name: "Replace token" }));
  answer = () => Response.json(chat);
  await userEvent.type(shown.getByLabelText("Token of the bot"), "123:new{Enter}");
  await shown.findByRole("button", { name: "Replace token" });
  const login = { network: "telegram", token: "123:new", chat: "-1001234567890" };
  expect(requests).toEqual([[`PUT /api/accounts/${chat.channel}`, login]]);
});

const TOWN = channelLike({
  service: "direct",
  platform: "discord",
  name: "Acme #news",
  handle: "Piggy",
});

const room: Account = {
  channel: newId(),
  network: "discord",
  link: "https://discord.com/channels/100/200",
  checked_at: 1_700_000_000,
  error: null,
};

test("adds the bot to a server on Discord, and finds its channels", async () => {
  openSettings([]);
  const accounts = await panel("Accounts");
  await userEvent.click(await accounts.findByRole("button", { name: "Add account" }));
  await userEvent.click(accounts.getByRole("radio", { name: "Discord" }));
  accounts.getByRole("link", { name: "make a new application" });
  const token = accounts.getByLabelText("Token of the bot");
  await userEvent.type(token, "secret");
  const find = () => userEvent.click(accounts.getByRole("button", { name: "Find it" }));
  const invitation = "https://discord.com/oauth2/authorize?client_id=1";
  const found = (channels: object[], is_all = true) =>
    Response.json({ channels, is_all, invitation });
  answer = () => found([]);
  await find();
  await accounts.findByText(/^The bot cannot see a channel yet/);
  const invite = accounts.getByRole("link", { name: "Add the bot to a server" });
  expect(invite.getAttribute("href")).toBe(invitation);

  const news = { link: room.link, name: "#news", server: "Acme" };
  const other = { link: "https://discord.com/channels/101/201", name: "#news", server: "Bakers" };
  answer = () => found([news, other], false);
  await find();
  await accounts.findByText(/^Found 2\. Piggy only looked at the first 20 servers/);
  // The bot can still be missing on a server.
  accounts.getByRole("link", { name: "Add the bot to a server" });
  accounts.getByRole("radio", { name: "#news Bakers" });
  await userEvent.click(accounts.getByRole("radio", { name: "#news Acme" }));
  expect(accounts.getByLabelText<HTMLInputElement>("Link to the channel").value).toBe(room.link);
  answer = () => Response.json(room);
  stored = [room];
  await userEvent.click(accounts.getByRole("button", { name: "Connect" }));
  await accounts.findByText("Connected.");
  const search = "POST /api/accounts/discord/channels";
  expect(requests).toEqual([
    [search, { token: "secret" }],
    [search, { token: "secret" }],
    ["POST /api/accounts", { network: "discord", token: "secret", link: room.link }],
  ]);
});

test("a new token for a channel on Discord does not need the link again", async () => {
  await receive("channel", TOWN, room.channel);
  openSettings([room]);
  const shown = await panel("Discord (Acme #news)");
  await userEvent.click(shown.getByRole("button", { name: "Replace token" }));
  answer = () => Response.json(room);
  await userEvent.type(shown.getByLabelText("Token of the bot"), "new{Enter}");
  await shown.findByRole("button", { name: "Replace token" });
  const login = { network: "discord", token: "new", link: room.link };
  expect(requests).toEqual([[`PUT /api/accounts/${room.channel}`, login]]);
});

test("adds an account on Dev.to with its key only", async () => {
  openSettings([]);
  const accounts = await panel("Accounts");
  await userEvent.click(await accounts.findByRole("button", { name: "Add account" }));
  await userEvent.click(accounts.getByRole("radio", { name: "Dev.to" }));
  expect(accounts.getByRole("link", { name: "Open that page" }).getAttribute("href")).toBe(
    "https://dev.to/settings/extensions",
  );
  const { channel, checked_at, error } = account;
  const added = { channel, network: "devto", checked_at, error };
  answer = () => Response.json(added);
  stored = [added];
  await userEvent.type(accounts.getByLabelText("API key"), "key");
  await userEvent.click(accounts.getByRole("button", { name: "Connect" }));
  await accounts.findByText("Connected.");
  accounts.getByRole("button", { name: "Replace API key" });
  expect(requests).toEqual([["POST /api/accounts", { network: "devto", key: "key" }]]);
});

test("adds a site with WordPress, and leads to the page with its passwords", async () => {
  openSettings([]);
  const accounts = await panel("Accounts");
  await userEvent.click(await accounts.findByRole("button", { name: "Add account" }));
  await userEvent.click(accounts.getByRole("radio", { name: "WordPress" }));
  const address = accounts.getByLabelText("Address of your site");
  const profile = "/wp-admin/profile.php#application-passwords-section";
  for (const [typed, site] of [
    ["example.com", "https://example.com"],
    ["https://example.com/blog/", "https://example.com/blog"],
    ["https://example.com/blog/wp-admin/index.php?a=b", "https://example.com/blog"],
    ["https://example.com/wp-login.php", "https://example.com"],
  ]) {
    await userEvent.clear(address);
    expect(accounts.queryByRole("link", { name: "Open that page" })).toBeNull();
    await userEvent.type(address, typed ?? "");
    const link = accounts.getByRole("link", { name: "Open that page" });
    expect(link.getAttribute("href")).toBe(site + profile);
  }
  await userEvent.type(accounts.getByLabelText("Username"), "pig");
  await userEvent.type(accounts.getByLabelText("Application password"), "abcd efgh");
  const login = { server: "https://example.com/wp-login.php", username: "pig" };
  const known = { server: "https://example.com/blog", username: "pig" };
  const added = { ...account, network: "wordpress", ...known };
  answer = () => Response.json(added);
  stored = [added];
  await userEvent.click(accounts.getByRole("button", { name: "Connect" }));
  await accounts.findByText("Connected to example.com/blog.");
  expect(requests).toEqual([
    ["POST /api/accounts", { network: "wordpress", ...login, password: "abcd efgh" }],
  ]);

  // Only the password is missing when it is replaced.
  await userEvent.click(accounts.getByRole("button", { name: "Replace application password" }));
  const values = ["Address of your site", "Username", "Application password"].map(
    (name) => accounts.getByLabelText<HTMLInputElement>(name).value,
  );
  expect(values).toEqual([known.server, known.username, ""]);
});

test("the network cannot be changed while the server tries the login", async () => {
  openSettings([]);
  const accounts = await panel("Accounts");
  await userEvent.click(await accounts.findByRole("button", { name: "Add account" }));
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
  expect(document.activeElement).toBe(accounts.getByRole("button", { name: "Add account" }));
});

test("shows whose account it is, where, and whether it works", async () => {
  const shown = await openBakery();
  shown.getByText("The Bakery · @bakery@example.social");
  shown.getByText("Connected to example.social.");
  shown.getByText(/^It works\. Last checked .*2023/);

  stored = [{ ...account, error: "Mastodon cannot be reached." }];
  answer = () => Response.json(stored[0]);
  await userEvent.click(shown.getByRole("button", { name: "Refresh" }));
  const status = shown.getByRole("status");
  await expect.poll(() => status.textContent).toMatch(/^Mastodon cannot be reached\. Last checked/);
  expect(requests).toEqual([[`POST /api/accounts/${account.channel}/refresh`, undefined]]);
});

test("shows at once that a token stopped working while Piggy published", async () => {
  const shown = await openBakery();
  const note = "Mastodon does not accept the access token any more.";
  await act(() => receive("channel", { ...BAKERY, state: "reconnect", note }, account.channel));
  await shown.findByText(/^Mastodon does not accept the access token any more\. Last checked/);
});

test("follows what another device adds and removes", async () => {
  const cafe = { ...account, channel: newId() };
  await openBakery();
  stored = [account, cafe];
  await act(() => receive("channel", { ...BAKERY, name: "Cafe" }, cafe.channel));
  await panel("Mastodon (Cafe)");

  stored = [cafe];
  await act(() => receive("channel", { ...BAKERY, state: "gone" }, account.channel));
  const isShown = () => screen.queryByRole("region", { name: "Mastodon (The Bakery)" }) !== null;
  await expect.poll(isShown).toBe(false);
  await panel("Mastodon (Cafe)");
});

test.each(["here", "on another device"])(
  "an older list does not bring back an account that was removed %s",
  async (place) => {
    const shown = await openBakery();
    await shown.findByText(/^It works/);
    // The server answers slowly, with what it had before.
    let finish: ((response: Response) => void) | undefined;
    list = () => new Promise((resolve) => (finish = resolve));
    await act(() => receive("channel", { ...BAKERY, name: "Cafe" }));
    await expect.poll(() => finish).toBeDefined();

    list = () => Response.json([]);
    if (place === "here") {
      answer = () => new Response(null, { status: 204 });
      await userEvent.click(shown.getByRole("button", { name: "Remove" }));
      const name = "Remove Mastodon (The Bakery)";
      await userEvent.click(await shown.findByRole("button", { name }));
    } else {
      await act(() => receive("channel", { ...BAKERY, state: "gone" }, account.channel));
    }
    const isShown = () => screen.queryByRole("region", { name: "Mastodon (The Bakery)" }) !== null;
    await expect.poll(isShown).toBe(false);
    await act(async () => finish?.(Response.json([account])));
    expect(isShown()).toBe(false);
  },
);

test("does not say that a removed account works if the list cannot be loaded", async () => {
  const shown = await openBakery();
  await shown.findByText(/^It works/);
  list = () => Response.json({ error: "Something went wrong." }, { status: 500 });
  await act(() => receive("channel", { ...BAKERY, state: "gone" }, account.channel));
  await shown.findByText("This account is not connected any more.");
  expect(shown.queryByText(/^It works|^Connected/)).toBeNull();
  const accounts = await panel("Accounts");
  await accounts.findByText("Something went wrong.");

  list = () => Response.json([]);
  await userEvent.click(accounts.getByRole("button", { name: "Try again" }));
  const isShown = () => screen.queryByRole("region", { name: "Mastodon (The Bakery)" }) !== null;
  await expect.poll(isShown).toBe(false);
  expect(accounts.queryByText("Something went wrong.")).toBeNull();
});

test("notices that another device has replaced a token", async () => {
  const error = "Mastodon does not accept the access token any more.";
  const shown = await openBakery({ ...account, error });
  await act(() =>
    receive("channel", { ...BAKERY, state: "reconnect", note: error }, account.channel),
  );
  await shown.findByText(/^Mastodon does not accept/);
  stored = [account];
  await act(() => receive("channel", BAKERY, account.channel));
  await shown.findByText(/^It works/);
});

test("says why the accounts cannot be shown, and tries again", async () => {
  openSettings([account]);
  const load = fetchMock.getMockImplementation();
  fetchMock.mockImplementation(async (path, init) =>
    path === "/api/accounts"
      ? Response.json({ error: "Something went wrong." }, { status: 500 })
      : (load?.(path, init) as Promise<Response>),
  );
  const shown = await panel("Accounts");
  const alert = await shown.findByRole("alert");
  expect(alert.textContent).toBe("Something went wrong.");
  // It is not clear whether there are any.
  expect(shown.queryByRole("button", { name: "Add account" })).toBeNull();
  if (load) {
    fetchMock.mockImplementation(load);
  }
  await userEvent.click(shown.getByRole("button", { name: "Try again" }));
  // The button is gone, and the focus has to stay near.
  expect(document.activeElement?.textContent).toBe("Accounts");
  await shown.findByText("Connected to example.social.");
  expect(shown.queryByText("Something went wrong.")).toBeNull();
});

test("replaces a token, but not with that of another account", async () => {
  const shown = await openBakery();
  await userEvent.click(shown.getByRole("button", { name: "Replace token" }));
  expect(document.activeElement?.textContent).toContain("The Bakery");
  const server = shown.getByLabelText<HTMLInputElement>("Address of your server");
  expect(server.value).toBe("https://example.social/");
  await userEvent.type(shown.getByLabelText("Access token"), "new");
  const error =
    "This belongs to another account, The Café (@cafe@example.social). Nothing was changed.";
  answer = () => Response.json({ error }, { status: 422 });
  await userEvent.click(shown.getByRole("button", { name: "Connect" }));
  await shown.findByText(error);

  answer = () => Response.json(account);
  await userEvent.click(shown.getByRole("button", { name: "Connect" }));
  await shown.findByRole("button", { name: "Replace token" });
  const login = { network: "mastodon", server: "https://example.social/", token: "new" };
  // The server has to know which account it is for.
  expect(requests).toEqual(Array(2).fill([`PUT /api/accounts/${account.channel}`, login]));
});

test("warns about the posts that wait for an account before it is removed", async () => {
  const { channel } = account;
  const later = { channel, state: "pending", due_at: now() + 7200 } as const;
  await receive("delivery", deliveryLike(later));
  await receive("delivery", deliveryLike({ ...later, state: "published" }));
  const row = await receive("delivery", deliveryLike({ ...later, channel: newId() }));
  const shown = await openBakery();
  fireEvent.click(shown.getByRole("button", { name: "Remove" }));
  // Until the browser has counted them, there is no warning.
  const remove = shown.getByRole<HTMLButtonElement>("button", { name: /^Remove Mastodon/ });
  expect(remove.disabled).toBe(true);
  await expect.poll(() => remove.disabled).toBe(false);
  shown.getByText(
    "1 post waits in Piggy for this account. It does not go out unless you add the account again before its time.",
  );
  await act(() => receive("delivery", deliveryLike(later), row));
  await shown.findByText(/^2 posts wait in Piggy for this account\. They do not go out unless/);
  await userEvent.click(shown.getByRole("button", { name: "Keep it" }));
  expect(requests).toEqual([]);

  await userEvent.click(shown.getByRole("button", { name: "Remove" }));
  answer = () => new Response(null, { status: 204 });
  stored = [];
  await userEvent.click(shown.getByRole("button", { name: "Remove Mastodon (The Bakery)" }));
  await expect.poll(() => document.activeElement?.textContent).toBe("Accounts");
  expect(screen.queryByRole("region", { name: "Mastodon (The Bakery)" })).toBeNull();
  expect(requests).toEqual([[`DELETE /api/accounts/${channel}`, undefined]]);
});
