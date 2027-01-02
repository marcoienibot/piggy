import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { channelLike, deliveryLike, receive } from "../publish/testing";
import { type Delivery, NO_CHANNELS, type Post, type Segment } from "../sync/db";
import { newId } from "../sync/ids";
import {
  closeBrowser,
  fetchMock,
  openBrowser,
  rememberSignedIn,
  session,
  storedImage,
} from "../testing";
import { textOf, wordsOf } from "./search";

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
});
afterEach(closeBrowser);

const segment = (text: string, ...media_ids: string[]): Segment => ({
  id: newId(),
  text,
  media_ids,
});
const postLike = (text: string, post: Partial<Post> = {}): Post => ({
  segments: [segment(text)],
  copies: [],
  deleted_at: null,
  ...NO_CHANNELS,
  ...post,
});
const content = (text: string) => ({ segments: [{ id: newId(), text, media: [] }], settings: {} });

/** A post that went to a channel, or is on its way there. */
async function send(post: Post, channel: string, delivery: Partial<Delivery>) {
  const id = await receive("post", post);
  const sent = { post: id, channel, content: content(post.segments[0]?.text ?? ""), ...delivery };
  await receive("delivery", deliveryLike(sent));
}

const PUBLISHED = { state: "published", published_at: 1_000 } as const;

const field = () => screen.findByRole<HTMLInputElement>("searchbox");
const look = async (text: string) => fireEvent.change(await field(), { target: { value: text } });
const link = (name: string | RegExp) => screen.findByRole("link", { name });
const page = (name: string) => within(screen.getByRole("navigation")).getByRole("link", { name });

function show(path: string) {
  history.replaceState(null, "", path);
  render(<App />);
}

/** The posts in the list, by the first word of each. */
function listed() {
  const previews = [...document.querySelectorAll(".preview")];
  return previews.map(({ textContent }) => textContent?.split(" ")[0]);
}

const expectListed = (...posts: string[]) => vi.waitFor(() => expect(listed()).toEqual(posts));

test.each([
  ["cafe", "Café", true],
  ["CAFÉ", "the cafe", true],
  ["oven new", "A new oven", true],
  ["new cafe", "A new oven", false],
  ["our", "sourdough", true],
  ["strasse", "Straße", true],
  ["straße", "STRAẞE", true],
  ["istanbul", "İstanbul", true],
  ["σοφος", "ΣΟΦΟΣ", true],
  ["dont", "I don’t", true],
  ["hello", "𝗛𝗲𝗹𝗹𝗼", true],
  ["旅行", "京都への旅行です", true],
  ["旅行　京都", "京都への旅行です", true],
  ["कि", "का", false],
  ["bread salt", "bread\nsalt", true],
  ["null", "bread", false],
])("%s in “%s”: %s", (search, text, isFound) => {
  const channel = { ...channelLike({ handle: null }), id: "1", network: "x", platformName: "X" };
  const named = new Map([["1", { ...channel, account: "", label: "" }]]);
  const row = {
    entity: "post" as const,
    id: newId(),
    seq: 0,
    version: 0,
    server: null,
    local: null,
  };
  const post = postLike(text, { channels: ["1"] });
  const entry = { row, post, progress: [], media: new Map() };
  const all = textOf(entry, named, new Map());
  expect(wordsOf(search).every((word) => all.includes(word))).toBe(isFound);
});

test("finds a draft by everything that it has", async () => {
  const image = await receive("media", storedImage("A pig in the sun"));
  const channel = await receive("channel", channelLike({ platform: "mastodon", name: "Bakery" }));
  const variant = { segments: null, settings: {}, reminder: null };
  await receive("post", postLike("Thread", { segments: [segment("Thread"), segment("flour")] }));
  await receive("post", postLike("Image", { segments: [segment("Image", image)] }));
  await receive("post", postLike("Channel", { channels: [channel] }));
  const own = { ...variant, segments: [segment("water")] };
  await receive("post", postLike("Own", { variants: { [channel]: own } }));
  const settings = { subreddit: [{ value: { title: "Yeast", id: "salt" } }] };
  await receive("post", postLike("Title", { variants: { [channel]: { ...variant, settings } } }));
  await receive("post", postLike("Copy", { copies: [{ id: newId(), of: "", text: "sugar" }] }));

  show("/drafts");
  for (const [search, ...found] of [
    ["flour", "Thread"],
    ["sun pig", "Image"],
    ["mastodon", "Channel"],
    ["bakery", "Channel"],
    ["@acme", "Channel"],
    ["water", "Own"],
    ["yeast", "Title"],
    ["salt"],
    ["sugar", "Copy"],
  ] as const) {
    await look(search);
    await expectListed(...found);
  }
  await look("");
  await expectListed("Copy", "Title", "Own", "Channel", "Image", "Thread");
});

test("finds a published post by what went out, and where", async () => {
  const mastodon = await receive("channel", channelLike({ platform: "mastodon" }));
  const bluesky = await receive("channel", channelLike({ platform: "bluesky" }));
  const channels = [mastodon, bluesky];
  const texts_with_names = ["Bread for @{Alice Rossi}"];
  const before = { ...PUBLISHED, content: content("Bread for sale"), texts_with_names };
  await send(postLike("Rolls", { channels }), mastodon, before);
  await send(postLike("Cake", { channels }), bluesky, PUBLISHED);

  show("/published");
  await look("rolls sale");
  await expectListed("Bread");
  await look("alice rossi");
  await expectListed("Bread");
  await look("");
  await expectListed("Cake", "Bread");
  await look("mastodon");
  await expectListed("Bread");
});

test("finds what a draft has now, and what its card shows", async () => {
  const channel = await receive("channel", channelLike({}));
  const old = { content: content("Bread for sale") };
  await send(postLike("Rolls", { channels: [channel] }), channel, { ...old, state: "canceled" });
  await send(postLike("Cake", { channels: [channel] }), channel, { ...old, state: "failed" });
  await send(postLike("Pie"), channel, { ...old, state: "failed" });
  show("/drafts");
  await look("sale");
  await expectListed("Cake");
});

test("finds what is scheduled in its section", async () => {
  const channel = await receive("channel", channelLike({}));
  const later = { state: "scheduled", due_at: Date.now() } as const;
  await send(postLike("Bread", { channels: [channel] }), channel, later);
  await send(postLike("Cake", { channels: [channel] }), channel, { state: "failed" });

  show("/scheduled");
  await screen.findByRole("region", { name: "Needs attention" });
  await look("bread");
  await expectListed("Bread");
  screen.getByRole("region", { name: "Scheduled" });
  expect(screen.queryByRole("region", { name: "Needs attention" })).toBeNull();
});

test("the post that got to a channel last is the first one", async () => {
  const channel = await receive("channel", channelLike({}));
  const id = await receive("post", postLike("Again"));
  const again = { ...PUBLISHED, post: id, content: content("Again") };
  await receive("delivery", deliveryLike({ ...again, channel, published_at: 1_000 }));
  await receive("delivery", deliveryLike({ ...again, published_at: 3_000 }));
  await send(postLike("Once"), channel, { ...PUBLISHED, published_at: 2_000 });
  show("/published");
  await expectListed("Again", "Once");
});

test("coming back from a post shows the same results at the same place", async () => {
  await receive("post", postLike("Bread"));
  await receive("post", postLike("Cake"));
  const scrollTo = vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  show("/drafts");
  const { length } = history;
  await userEvent.type(await field(), "bre ad");
  await expectListed("Bread");
  expect(history.length).toBe(length);
  expect(new URLSearchParams(location.search).get("q")).toBe("bre ad");

  vi.stubGlobal("scrollY", 700);
  await userEvent.click(await link(/^Bread/));
  await screen.findByRole("heading", { level: 1, name: "Draft" });
  history.back();
  expect((await field()).value).toBe("bre ad");
  expect(listed()).toEqual(["Bread"]);
  expect(scrollTo.mock.calls).toEqual([[0, 700]]);
  expect(document.activeElement?.textContent).toMatch(/^Bread/);

  // The page begins from the start, as with any other link that leads there.
  await userEvent.click(page("Drafts"));
  await expectListed("Cake", "Bread");
  expect((await field()).value).toBe("");
  expect(location.search).toBe("");
});

test.each([
  ["Drafts", { state: "failed" }],
  ["Scheduled", { state: "scheduled", due_at: 1_000 }],
  ["Published", PUBLISHED],
] as const)(
  "%s: the menu leads from a search to the whole list, and back",
  async (name, delivery) => {
    const channel = await receive("channel", channelLike({}));
    await send(postLike("Bread"), channel, delivery);
    await send(postLike("Cake"), channel, delivery);
    const places: unknown[] = [];
    vi.spyOn(window, "scrollTo").mockImplementation((...to: unknown[]) => {
      places.push([to, listed()]);
    });
    show(`/${name.toLowerCase()}`);
    await look("bread");
    await expectListed("Bread");
    vi.stubGlobal("scrollY", 700);
    await userEvent.click(page(name));
    await vi.waitFor(() => expect(listed()).toHaveLength(2));
    expect((await field()).value).toBe("");
    // The browser scrolls to what has the focus.
    expect(document.activeElement).toBe(screen.getByRole("heading", { level: 1, name }));
    expect(places).toEqual([]);
    // Once more adds nothing to the history: one step still leads back.
    await userEvent.click(page(name));
    await vi.waitFor(() => expect(listed()).toHaveLength(2));

    history.back();
    await expectListed("Bread");
    expect((await field()).value).toBe("bread");
    expect(places).toEqual([[[0, 700], ["Bread"]]]);
  },
);

test("says that nothing was found, and where else to look", async () => {
  const channel = await receive("channel", channelLike({}));
  await receive("post", postLike("Bread"));
  await send(postLike("Cake & tea"), channel, PUBLISHED);
  show("/drafts");
  await look("& tea");
  await screen.findByRole("heading", { name: "No drafts found" });
  await userEvent.click(screen.getByRole("button", { name: "Clear search" }));
  await expectListed("Bread");
  expect(document.activeElement).toBe(await field());
  expect(location.search).toBe("");
  expect(screen.queryByText("On other pages:")).toBeNull();

  await look("& tea");
  await userEvent.click(await link("1 published post"));
  await screen.findByRole("heading", { level: 1, name: "Published" });
  expect((await field()).value).toBe("& tea");
  await expectListed("Cake");
});

test("a screen reader hears how many there are when the user stops typing", async () => {
  await receive("post", postLike("Bread"));
  await receive("post", postLike("Rye bread"));
  show("/drafts");
  await look("bread");
  await expectListed("Rye", "Bread");
  const heard: (string | null)[] = [];
  const status = (await field()).nextElementSibling as Element;
  expect([status.getAttribute("role"), status.textContent]).toEqual(["status", ""]);
  const observer = new MutationObserver(() => heard.push(status.textContent));
  observer.observe(status, { childList: true, characterData: true, subtree: true });
  await userEvent.type(await field(), " rye");
  await vi.waitFor(() => expect(heard.filter(Boolean)).toEqual(["1 draft found"]), 3_000);

  // The same number of another search is news too.
  await userEvent.type(await field(), "{Backspace}");
  await vi.waitFor(
    () => expect(heard.filter(Boolean)).toEqual(["1 draft found", "1 draft found"]),
    3_000,
  );
  observer.disconnect();
});

test("there is no field when there is nothing to search", async () => {
  show("/drafts?q=bread");
  await screen.findByText("No drafts yet");
  expect(screen.queryByRole("searchbox")).toBeNull();
  await act(() => receive("post", postLike("Bread")));
  expect((await field()).value).toBe("bread");
});
