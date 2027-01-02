import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Dexie } from "dexie";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { App } from "../App";
import {
  type Channel,
  type Delivery,
  db,
  NO_CHANNELS,
  POSTING_TIMES,
  type Post,
  type Publish,
  type Row,
  rowsOf,
  type Segment,
  type StoredFile,
  type Variant,
  type WireRow,
} from "../sync/db";
import { newId } from "../sync/ids";
import {
  addChannel,
  countChanges,
  inOrder,
  publish,
  removeChannel,
  reschedule,
  savePost,
  savePostingTimes,
  saveSettings,
  saveVariant,
  unschedule,
} from "../sync/mutations";
import { finishPush, refuseUpload } from "../sync/outbox";
import {
  closeBrowser,
  fetchMock,
  openBrowser,
  rememberSignedIn,
  session,
  storedImage,
} from "../testing";
import { offeredTimes } from "./offeredTimes";
import { channelLike, deliveryLike, receive, sendAll, storedPost } from "./testing";
import { formatTime, now, toLocalInput } from "./time";
import { loadNextFree } from "./useNextFree";

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
});
afterEach(closeBrowser);

const X = channelLike({});
const LINKEDIN = channelLike({ platform: "linkedin", name: "Acme Inc" });
const PINTEREST = channelLike({
  platform: "pinterest",
  boards: [{ id: "board-1", name: "Ideas" }],
});
const REDDIT = channelLike({
  service: "postiz",
  platform: "reddit",
  tools: ["subreddits", "restrictions"].map((name) => ({ name, description: "", params: [] })),
});

const MASTODON = channelLike({ service: "direct", platform: "mastodon", name: "Bakery" });
const BLUESKY = channelLike({ service: "direct", platform: "bluesky", name: "Bakery" });
const DEVTO = channelLike({ service: "direct", platform: "devto", name: "Bakery" });
const TELEGRAM = channelLike({
  service: "direct",
  platform: "telegram",
  name: "Acme News",
  handle: "acmenews",
});
const DISCORD = channelLike({
  service: "direct",
  platform: "discord",
  name: "Acme #news",
  handle: "Piggy",
});

const NO_POST: Post = { segments: [], copies: [], deleted_at: null, ...NO_CHANNELS };
const segment = (text: string): Segment => ({ id: newId(), text, media_ids: [] });
const content = (text: string) => ({ segments: [{ id: newId(), text, media: [] }], settings: {} });

/** Opens a post that the server has, for some channels. */
async function open(text: string, ...channels: Channel[]) {
  const id = newId();
  await savePost(db, id, [], [segment(text)]);
  const ids: string[] = [];
  for (const channel of channels) {
    ids.push(await receive("channel", channel));
    await addChannel(db, id, ids.at(-1) ?? "", {});
  }
  await sendAll();
  history.replaceState(null, "", `/drafts/${id}`);
  render(<App />);
  await screen.findByRole("textbox", { name: "Text" });
  return { id, channels: ids };
}

const button = (name: string | RegExp) => screen.findByRole("button", { name });
const tab = (name: RegExp) => screen.findByRole("tab", { name });
const textbox = () => screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Text" });

async function published() {
  const entries = await db.outbox.toArray();
  return entries.flatMap(({ change }) => (change.type === "publish" ? [change as Publish] : []));
}

function show(path: string) {
  history.replaceState(null, "", path);
  render(<App />);
}

test("a channel is chosen and taken out with one tap", async () => {
  const { id } = await open("Hello");
  await act(() => receive("channel", X));
  const chip = await screen.findByRole("checkbox", { name: "X Acme" });
  await userEvent.click(chip);
  await tab(/^X/);
  expect((await storedPost(id))?.channels).toHaveLength(1);
  await userEvent.click(chip);
  await vi.waitFor(() => expect(screen.queryByRole("tab")).toBeNull());
  expect((await storedPost(id))?.channels).toEqual([]);
});

test("a channel that is chosen right before the first word does not add a blank post", async () => {
  await receive("channel", X);
  show(`/drafts/${newId()}`);
  const chip = await screen.findByRole("checkbox", { name: "X Acme" });
  // Like a slow device: the editor does not show what the channel has stored before the user types.
  const release = pause();
  await userEvent.click(chip);
  await userEvent.type(textbox(), "Hello");
  expect(await db.outbox.count()).toBe(0);
  release();
  await tab(/^X/);

  const changes = await vi.waitFor(async () => {
    const entries = await db.outbox.orderBy("n").toArray();
    expect(entries).toHaveLength(3);
    return entries.map(({ change }) => change);
  });
  // The server would keep both if the text was for another post than the blank one.
  const [blank] = changes[0]?.type === "save_post" ? changes[0].segments : [];
  expect(changes).toMatchObject([
    { type: "save_post", base: [blank], segments: [{ text: "" }] },
    { type: "save_channels" },
    { type: "save_post", base: [blank], segments: [{ ...blank, text: "Hello" }] },
  ]);
});

test("the same account in both services can be told apart, and Piggy warns about it", async () => {
  const twin = channelLike({ service: "postiz", platform: "x" });
  await open("Hello", X, twin);
  await screen.findByRole("checkbox", { name: "X Acme, via Buffer" });
  await screen.findByRole("checkbox", { name: "X Acme, via Postiz" });
  await tab(/^X \(Acme, via Postiz\)/);
  await screen.findByText(/^X in Buffer and X in Postiz seem to be the same account/);
});

test("two accounts with the same name can be told apart", async () => {
  await open("Hello", X, channelLike({ handle: "acme_news" }));
  await screen.findByRole("checkbox", { name: "X Acme, @acme" });
  await screen.findByRole("checkbox", { name: "X Acme, @acme_news" });
  await act(() => receive("channel", channelLike({ service: "postiz", platform: "x" })));
  await screen.findByRole("checkbox", { name: "X Acme, @acme_news, via Buffer" });
  await screen.findByRole("checkbox", { name: "X Acme, via Postiz" });
});

test("warns once if a Mastodon account can be one of two", async () => {
  const mine = { ...MASTODON, handle: "acme@one.example" };
  const other = { ...MASTODON, handle: "acme@two.example" };
  await open("Hello", mine, channelLike({ platform: "mastodon", handle: "acme" }), other);
  await screen.findByText(/^Mastodon in .* and Mastodon in .* seem to be the same account/);
  expect(screen.getAllByText(/seem to be the same account/)).toHaveLength(1);
});

test("a draft without channels leads to the settings", async () => {
  await open("Hello");
  await screen.findByText(/^To publish this, add an account in the/);
  await userEvent.click(within(screen.getByRole("main")).getByRole("link", { name: "settings" }));
  await screen.findByRole("heading", { name: "Accounts" });
});

test("the hint about accounts does not push the text down after it is there", async () => {
  const hints: boolean[] = [];
  const observer = new MutationObserver(() => {
    if (document.querySelector("textarea")) {
      hints.push(screen.queryByText(/^To publish this, add an account/) !== null);
    }
  });
  observer.observe(document.body, { childList: true, subtree: true });
  onTestFinished(() => observer.disconnect());
  await open("Hello");
  await screen.findByText(/^To publish this, add an account/);
  expect(hints[0]).toBe(true);
});

test("a draft without channels says how to publish it, if there is an account", async () => {
  await open("Hello");
  await screen.findByText(/^To publish this, add an account in the/);
  const hint = () => screen.queryByText("Choose a channel to publish this.");
  expect(hint()).toBeNull();
  await act(() => receive("channel", X));
  await vi.waitFor(() => expect(hint()).not.toBeNull());

  const chip = screen.getByRole("checkbox", { name: "X Acme" });
  await userEvent.click(chip);
  await button("Publish now on X");
  expect(hint()).toBeNull();
  await userEvent.click(chip);
  await vi.waitFor(() => expect(hint()).not.toBeNull());
});

/** Another post that the user has published, scheduled or tried to. Returns its id. */
async function asked(channels: string[], delivery: Parameters<typeof deliveryLike>[0] = {}) {
  const post = newId();
  for (const channel of channels) {
    await receive("delivery", deliveryLike({ post, channel, requested_at: 100, ...delivery }));
  }
  return post;
}

/** Opens a draft that does not exist yet. */
async function openNew() {
  const id = newId();
  show(`/drafts/${id}`);
  await screen.findByRole("textbox", { name: "Text" });
  return id;
}

const again = () => screen.queryByRole("button", { name: /^Same as last time/ });
const chosen = () =>
  screen
    .getAllByRole<HTMLInputElement>("checkbox")
    .filter(({ checked }) => checked)
    .map((box) => box.closest("label")?.querySelector("span:last-child")?.textContent);

test("one press chooses the channels of the last post, like a press on each of them", async () => {
  const x = await receive("channel", X);
  const facebook = await receive("channel", channelLike({ platform: "facebook" }));
  const linkedin = await receive("channel", LINKEDIN);
  await asked([x, linkedin], { requested_at: 50 });
  await asked([facebook, x]);
  const id = await openNew();
  expect(chosen()).toEqual([]);
  const chip = screen.getByRole("checkbox", { name: "X Acme" });
  await button("Same as last time: Facebook and X");
  await userEvent.click(chip);
  await button("Publish now on X");
  expect(again()).toBeNull();
  await userEvent.click(chip);
  await userEvent.click(await button("Same as last time: Facebook and X"));
  await screen.findByText("Chosen: Facebook and X");
  expect(document.activeElement).toBe(screen.getByRole("group", { name: "Channels" }));
  await vi.waitFor(() => expect(chosen()).toEqual(["Facebook Acme", "X Acme"]));
  expect(again()).toBeNull();
  expect(await storedPost(id)).toMatchObject({
    channels: [facebook, x],
    variants: { [facebook]: { settings: { type: "post" } } },
  });

  // What the channels start with is no news to the user.
  await userEvent.type(textbox(), "Hello");
  await tab(/^X275 left/);
  await userEvent.click(await button("Publish now on 2 channels"));
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
});

test("the channels of the last post are only offered if that saves a press", async () => {
  const x = await receive("channel", X);
  const linkedin = await receive("channel", LINKEDIN);
  const broken = await receive("channel", channelLike({ platform: "threads", state: "reconnect" }));
  const gone = await receive("channel", channelLike({ platform: "pinterest", state: "gone" }));
  // Nobody has published this, and an agent can have chosen the channels.
  const draft = newId();
  await savePost(db, draft, [], [segment("Draft")]);
  await addChannel(db, draft, x, {});
  await addChannel(db, draft, linkedin, {});
  await openNew();
  expect(again()).toBeNull();
  cleanup();

  await asked([x, broken, gone, newId()]);
  await openNew();
  expect(again()).toBeNull();
  cleanup();

  await asked([x, broken, linkedin], { requested_at: 200 });
  await openNew();
  await button("Same as last time: LinkedIn and X");
});

test("the last post is the one that the user asked for last, where it did not fail", async () => {
  const x = await receive("channel", X);
  const linkedin = await receive("channel", LINKEDIN);
  const pinterest = await receive("channel", PINTEREST);
  // It failed on two channels. The user has tried one of them again alone, and left out the other one.
  const post = await asked([x], { state: "published" });
  await receive("delivery", deliveryLike({ post, channel: pinterest, state: "failed" }));
  await receive("delivery", deliveryLike({ post, channel: linkedin, requested_at: 300 }));
  await asked([x, pinterest], { requested_at: 200 });
  await asked([linkedin, pinterest], { requested_at: 400, state: "canceled" });
  const taken = await asked([linkedin, pinterest], { requested_at: 500 });
  const rows = (await rowsOf(db, "delivery").toArray()) as Row<"delivery">[];
  const deliveries = rows.flatMap(({ server }) => (server?.post === taken ? [server] : []));
  await unschedule(db, taken, deliveries);
  await asked([linkedin, pinterest], { requested_at: 600, state: "failed" });
  await openNew();
  await button("Same as last time: LinkedIn and X");

  // Another device does not change the button under the finger of the user.
  await act(async () => {
    await asked([x, pinterest], { requested_at: 700 });
    await receive("channel", channelLike({ platform: "threads" }));
  });
  // By now, the page has what came before this.
  await screen.findByRole("checkbox", { name: "Threads Acme" });
  expect(again()?.textContent).toBe("Same as last time: LinkedIn and X");
  cleanup();

  // The server does not know this one yet.
  const waiting = [linkedin, x, pinterest].map((channel) => ({
    channel,
    reminder: false,
    ...content("Hello"),
  }));
  await publish(db, newId(), { at: null, deliveries: waiting });
  await openNew();
  await button("Same as last time: LinkedIn, Pinterest and X");
});

test("of two posts from the same second, the last one is the one with the later request", async () => {
  const x = await receive("channel", X);
  await asked([x, await receive("channel", LINKEDIN)], { request: newId(2) });
  await asked([x, await receive("channel", PINTEREST)], { request: newId(1) });
  await openNew();
  await button("Same as last time: LinkedIn and X");
});

test("the last post is found behind many older deliveries", async () => {
  const x = await receive("channel", X);
  const older = Array.from({ length: 99 }, () => newId());
  await asked([x, await receive("channel", LINKEDIN), ...older]);
  await asked([x, await receive("channel", PINTEREST)], { requested_at: 200 });
  await openNew();
  await button("Same as last time: Pinterest and X");
});

test("the button gets no channel that it did not name at first", async () => {
  const pinterest = await receive("channel", PINTEREST);
  const threads = await receive("channel", channelLike({ platform: "threads", state: "gone" }));
  const others = [await receive("channel", X), await receive("channel", LINKEDIN)];
  await asked([...others, pinterest, threads]);
  await openNew();
  await button("Same as last time: LinkedIn, Pinterest and X");
  // On another device, while the user is pressing it.
  await act(() => receive("channel", channelLike({ platform: "threads" }), threads));
  await screen.findByRole("checkbox", { name: "Threads Acme" });
  await button("Same as last time: LinkedIn, Pinterest and X");

  await act(() => receive("channel", { ...PINTEREST, state: "gone" }, pinterest));
  await button("Same as last time: LinkedIn and X");
  await act(() => receive("channel", PINTEREST, pinterest));
  await screen.findByRole("checkbox", { name: "Pinterest Acme" });
  await userEvent.click(await button("Same as last time: LinkedIn and X"));
  await vi.waitFor(() => expect(chosen()).toEqual(["LinkedIn Acme Inc", "X Acme"]));
});

test("a post offers the channels of another one, and only while it is nowhere", async () => {
  const linkedin = await receive("channel", LINKEDIN);
  const pinterest = await receive("channel", PINTEREST);
  await asked([linkedin, await receive("channel", X)]);
  // Its channels were taken out on another device.
  const id = newId();
  await savePost(db, id, [], [segment("Hello")]);
  const own = { post: id, requested_at: 200 };
  const out = await receive("delivery", deliveryLike({ ...own, channel: linkedin }));
  const row = await receive("delivery", deliveryLike({ ...own, channel: pinterest }));
  show(`/drafts/${id}`);
  await screen.findByRole("heading", { level: 1, name: "Post" });
  await act(async () => {
    await receive("delivery", deliveryLike({ ...own, channel: pinterest, state: "canceled" }), row);
    const published = { ...own, channel: linkedin, state: "published" } as const;
    await receive("delivery", deliveryLike(published), out);
  });
  expect(await screen.findByRole("checkbox", { name: /^LinkedIn/ })).toHaveProperty(
    "checked",
    true,
  );
  expect(again()).toBeNull();

  await act(() =>
    receive("delivery", deliveryLike({ ...own, channel: linkedin, state: "canceled" }), out),
  );
  await button("Same as last time: LinkedIn and X");
});

test("says which account it was if there are two on the same network", async () => {
  const bakery = await receive("channel", MASTODON);
  const bluesky = await receive("channel", BLUESKY);
  await receive("channel", { ...MASTODON, name: "Marco" });
  await asked([bakery, bluesky]);
  await openNew();
  await button("Same as last time: Bluesky and Mastodon (Bakery)");
});

test("a double click that opens the draft chooses nothing, and one on the button opens no tab", async () => {
  await asked([await receive("channel", X), await receive("channel", LINKEDIN)]);
  await openNew();
  const press = again() as HTMLElement;
  const release = pause();
  const before = countChanges();
  // The first click was on the draft in the list.
  fireEvent.click(press, { detail: 2 });
  expect(countChanges()).toBe(before);
  // On a slow device, the button is still there for the second click.
  fireEvent.click(press);
  fireEvent.click(press);
  expect(countChanges()).toBe(before + 1);
  release();
  // The button was where this is now.
  fireEvent.click(await tab(/^X/), { detail: 2 });
  expect((await tab(/^All/)).getAttribute("aria-selected")).toBe("true");
});

test("says so if the channels could not be stored", async () => {
  await asked([await receive("channel", X), await receive("channel", LINKEDIN)]);
  await openNew();
  const put = vi.spyOn(db.rows, "put").mockRejectedValue(new Error("Quota exceeded"));
  await userEvent.click(again() as HTMLElement);
  await screen.findByText(/Quota exceeded/);
  put.mockRestore();
  expect(chosen()).toEqual([]);
  await userEvent.click(again() as HTMLElement);
  await screen.findByText("Chosen: LinkedIn and X");
  expect(screen.queryByText(/Quota exceeded/)).toBeNull();
});

test("warns about an account that has the post through the other service already", async () => {
  // Since then, the user moved it from Buffer to Postiz.
  const before = channelLike({ state: "gone" });
  const { id, channels } = await open("Hello", before, LINKEDIN);
  const out = { post: id, channel: channels[0], state: "published", published_at: now() } as const;
  const moved = await act(async () => {
    await receive("delivery", deliveryLike({ ...out, content: content("Hello") }));
    return receive("channel", channelLike({ service: "postiz", platform: "x" }));
  });
  await tab(/^LinkedIn/);
  expect(screen.queryByText(/seem to be the same account/)).toBeNull();
  await userEvent.click(await screen.findByRole("checkbox", { name: "X Acme, via Postiz" }));
  await screen.findByText(/seem to be the same account\. The post would appear there twice/);

  // It is too late to warn.
  await act(() => receive("delivery", deliveryLike({ ...out, channel: moved })));
  await vi.waitFor(() => expect(screen.queryByText(/seem to be the same account/)).toBeNull());
});

test("writing in the tab of a channel changes only its text", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  await userEvent.click(await tab(/^LinkedIn/));
  await screen.findByText(/^This is the shared text/);
  await userEvent.type(textbox(), " network");
  await screen.findByText("This text is only for LinkedIn (Acme Inc).");
  await vi.waitFor(async () => {
    const post = await storedPost(id);
    expect(post?.segments[0]?.text).toBe("Hello");
    expect(post?.variants[channels[1] ?? ""]?.segments?.[0]?.text).toBe("Hello network");
  });

  await userEvent.click(await button("Use shared text"));
  await vi.waitFor(() => expect(textbox().value).toBe("Hello"));
  expect(document.activeElement).toBe(await tab(/^LinkedIn/));
  await userEvent.click(await button("Undo"));
  await vi.waitFor(() => expect(textbox().value).toBe("Hello network"));
});

test("the shared text says when every channel has a text of its own", async () => {
  const { id } = await open("Hello", X, LINKEDIN);
  const note = () => screen.queryByText(/^No channel gets this text/)?.textContent;
  for (const name of [/^X/, /^LinkedIn/]) {
    await userEvent.click(await tab(/^All/));
    expect(note()).toBeUndefined();
    await userEvent.click(await tab(name));
    await userEvent.type(textbox(), " you");
    await screen.findByText(/^This text is only for/);
    expect(note()).toBeUndefined();
  }
  await userEvent.click(await tab(/^All/));
  expect(note()).toBe(
    "No channel gets this text: X (Acme) and LinkedIn (Acme Inc) have their own.",
  );
  await userEvent.click(screen.getByRole("checkbox", { name: "LinkedIn Acme Inc" }));
  await vi.waitFor(() => expect(note()).toBe("No channel gets this text: X (Acme) has its own."));

  // It is no reason not to publish.
  await userEvent.click(await button("Publish now on X"));
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
  const [request] = await published();
  expect(request).toMatchObject({ post: id, deliveries: [{ segments: [{ text: "Hello you" }] }] });
});

test("a channel that has the post already can have got the shared text", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  const [x = "", linkedin = ""] = channels;
  await act(async () => {
    await saveVariant(db, id, x, null, [segment("Hello X")]);
    const sent = { post: id, channel: linkedin, state: "published" } as const;
    await receive("delivery", deliveryLike({ ...sent, content: content("Hello") }));
  });
  const note = await screen.findByText(/^No other channel gets this text/);
  expect(note.textContent).toBe("No other channel gets this text: X (Acme) has its own.");
});

test("the shared text says nothing about a channel if there is none, or one that gets it", async () => {
  const { id, channels } = await open("Hello", X);
  const own = segment("Hello X");
  await act(() => saveVariant(db, id, channels[0] ?? "", null, [own]));
  const note = /^No channel gets this text/;
  await screen.findByText(note);
  await act(() => receive("channel", LINKEDIN));
  await userEvent.click(await screen.findByRole("checkbox", { name: "LinkedIn Acme Inc" }));
  await vi.waitFor(() => expect(screen.queryByText(note)).toBeNull());
  for (const name of ["LinkedIn Acme Inc", "X Acme"]) {
    await userEvent.click(screen.getByRole("checkbox", { name }));
  }
  await vi.waitFor(() => expect(screen.queryByRole("tab")).toBeNull());
  expect(screen.queryByText(note)).toBeNull();
});

/** Like a device that is slow: nothing is stored before the call of the function that this returns. */
function pause() {
  let release = () => {};
  const gate = new Promise<void>((resolve) => (release = resolve));
  inOrder(() => gate);
  // Otherwise the next test could not store anything if this one fails.
  onTestFinished(release);
  return release;
}

test("the text of a channel can be brought back before an older change, also at once", async () => {
  const { id, channels } = await open("Hello", X);
  await userEvent.click(await tab(/^X/));
  await userEvent.click(await button("Add to thread"));
  await userEvent.keyboard("More");
  await userEvent.click(await button("Remove post 1"));
  const own = async () => (await storedPost(id))?.variants[channels[0] ?? ""]?.segments;
  await vi.waitFor(async () => expect(await own()).toMatchObject([{ text: "More" }]));
  const release = pause();
  await userEvent.click(await button("Use shared text"));
  screen.getByText("X has the shared text again");
  await userEvent.click(await button("Undo"));
  release();
  await vi.waitFor(() => expect(screen.queryByText("X has the shared text again")).toBeNull());
  expect(await own()).toMatchObject([{ text: "More" }]);
  await userEvent.click(await button("Undo"));
  await vi.waitFor(async () =>
    expect(await own()).toMatchObject([{ text: "Hello" }, { text: "More" }]),
  );
});

test("what comes after the undo of a reset is stored after it, also on a slow device", async () => {
  const { id, channels } = await open("Hello", X);
  await userEvent.click(await tab(/^X/));
  await userEvent.type(textbox(), " X");
  const own = async () => (await storedPost(id))?.variants[channels[0] ?? ""]?.segments;
  await vi.waitFor(async () => expect(await own()).toMatchObject([{ text: "Hello X" }]));
  const resetAndUndo = async () => {
    const release = pause();
    await userEvent.click(await button("Use shared text"));
    await userEvent.click(await button("Undo"));
    return release;
  };
  const typing = await resetAndUndo();
  fireEvent.change(textbox(), { target: { value: "Hello X and more" } });
  typing();
  await vi.waitFor(() => expect(screen.queryByRole("button", { name: "Undo" })).toBeNull());
  await inOrder(async () => {});
  expect(await own()).toMatchObject([{ text: "Hello X and more" }]);
  expect(textbox().value).toBe("Hello X and more");

  const resetting = await resetAndUndo();
  await userEvent.click(await button("Use shared text"));
  resetting();
  await vi.waitFor(() => expect(textbox().value).toBe("Hello"));
  await inOrder(async () => {});
  expect(await own()).toBeNull();
});

test("an image of a channel comes back even if the channel got the shared text after it", async () => {
  const { id, channels } = await open("Hello", X);
  await userEvent.click(await tab(/^X/));
  const files = [new File(["bytes"], "pig.png", { type: "image/png" })];
  fireEvent.paste(textbox(), { clipboardData: { files, types: ["Files"] } });
  await userEvent.click(await button("Remove image"));
  const own = async () => (await storedPost(id))?.variants[channels[0] ?? ""]?.segments;
  await vi.waitFor(async () => expect(await own()).toMatchObject([{ media_ids: [] }]));
  await userEvent.click(await button("Use shared text"));
  await vi.waitFor(async () => expect(await own()).toBeNull());
  await screen.findByText("X has the shared text again");
  await userEvent.click(await button("Undo"));
  await vi.waitFor(async () => expect(await own()).toMatchObject([{ media_ids: [] }]));
  await vi.waitFor(() => expect(screen.queryByText("X has the shared text again")).toBeNull());
  await userEvent.click(await button("Undo"));
  await vi.waitFor(async () =>
    expect(await own()).toMatchObject([{ media_ids: [expect.any(String)] }]),
  );
});

/** Like a large video: a file that the user adds is not stored before the call of one of the functions that this returns. */
function holdFiles() {
  const store = db.blobs.bulkPut.bind(db.blobs);
  let finish = { store: () => {}, fail: (_: Error) => {} };
  const gate = new Promise<void>((resolve, reject) => (finish = { store: resolve, fail: reject }));
  vi.spyOn(db.blobs, "bulkPut").mockImplementationOnce(((files: StoredFile[]) =>
    Dexie.Promise.resolve(gate).then(() => store(files))) as never);
  return finish;
}

function pasteImage(field: Element = textbox()) {
  const files = [new File(["bytes"], "pig.png", { type: "image/png" })];
  fireEvent.paste(field, { clipboardData: { files, types: ["Files"] } });
}

/** The editor has the file now, whether it is stored or not. */
async function addHeld(files: ReturnType<typeof holdFiles>) {
  await screen.findByText("Adding files…");
  files.store();
  await vi.waitFor(() => expect(screen.queryByText("Adding files…")).toBeNull());
}

/** Adds a post with the text "More" to the thread, and a file to it. */
async function addPostWithFile() {
  await userEvent.click(await button("Add to thread"));
  await userEvent.keyboard("More");
  pasteImage(document.activeElement ?? document.body);
}

test("a post does not go out without a file that is still being added", async () => {
  await open("Hello", X);
  const files = holdFiles();
  pasteImage();
  await screen.findByText("Adding files…");
  // The editor does not wait for the file.
  await userEvent.type(textbox(), " you");
  await vi.waitFor(async () => expect(await db.outbox.count()).toBe(1));
  const submit = await button("Publish now on X");
  await userEvent.click(submit);
  await screen.findByText(/^This was not published, because not all files were in the post yet/);
  files.store();
  await screen.findByLabelText("Alt text");
  expect(screen.queryByText("Adding files…")).toBeNull();
  await inOrder(async () => {});
  expect(await published()).toEqual([]);

  await userEvent.click(submit);
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
  expect((await published())[0]?.deliveries).toMatchObject([
    { segments: [{ text: "Hello you", media: [{ alt_text: "" }] }] },
  ]);
});

test("a file also gets into the text of a tab that the user has left, and keeps what they wrote since", async () => {
  const { id } = await open("Hello", X);
  const files = holdFiles();
  pasteImage();
  await userEvent.click(await tab(/^X/));
  await screen.findByText(/^This is the shared text/);
  expect(screen.queryByText("Adding files…")).toBeNull();
  await userEvent.click(await button("Publish now on X"));
  await screen.findByText(/^This was not published, because not all files were in the post yet/);

  await userEvent.click(await tab(/^All/));
  await screen.findByText("Adding files…");
  await userEvent.type(textbox(), " you");
  files.store();
  await screen.findByLabelText("Alt text");
  expect(textbox().value).toBe("Hello you");
  await vi.waitFor(async () =>
    expect((await storedPost(id))?.segments).toMatchObject([
      { text: "Hello you", media_ids: [expect.any(String)] },
    ]),
  );
});

test("an editor goes on with the last words, also if it opens before they are stored", async () => {
  const { id } = await open("Before", X);
  const release = pause();
  fireEvent.change(textbox(), { target: { value: "After" } });
  await userEvent.click(await tab(/^X/));
  // This one still borrows what is stored.
  expect(textbox().value).toBe("Before");
  await userEvent.click(await tab(/^All/));
  expect(textbox().value).toBe("After");
  await userEvent.type(textbox(), " all");
  await userEvent.click(await tab(/^X/));
  release();
  await expectTexts(id, ["After all"]);
});

test("a file is added to the newest text, also in an editor that opened before that was stored", async () => {
  const { id } = await open("Before", X);
  const files = holdFiles();
  pasteImage();
  const release = pause();
  fireEvent.change(textbox(), { target: { value: "After" } });
  await userEvent.click(await tab(/^X/));
  await userEvent.click(await tab(/^All/));
  files.store();
  release();
  await screen.findByLabelText("Alt text");
  expect(textbox().value).toBe("After");
  await inOrder(async () => {});
  expect((await storedPost(id))?.segments).toMatchObject([
    { text: "After", media_ids: [expect.any(String)] },
  ]);
});

test("what the user types while it is the turn of a file does not take the file away again", async () => {
  const { id } = await open("Hello", X);
  const files = holdFiles();
  pasteImage();
  const release = pause();
  const before = countChanges();
  files.store();
  await vi.waitFor(() => expect(countChanges()).toBe(before + 1));
  fireEvent.change(textbox(), { target: { value: "Hello you" } });
  const between = inOrder(async () => (await storedPost(id))?.segments);
  fireEvent.change(textbox(), { target: { value: "Hello you all" } });
  await userEvent.click(await tab(/^X/));
  release();
  const media_ids = [expect.any(String)];
  expect(await between).toMatchObject([{ text: "Hello you", media_ids }]);
  await inOrder(async () => {});
  expect((await storedPost(id))?.segments).toMatchObject([{ text: "Hello you all", media_ids }]);
});

test("a file gets into a text that no editor shows any more, after the last words", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  const [x = ""] = channels;
  for (const name of [/^All/, /^X/]) {
    await userEvent.click(await tab(name));
    const files = holdFiles();
    pasteImage();
    await screen.findByText("Adding files…");
    const release = pause();
    if (name.test("All")) {
      fireEvent.change(textbox(), { target: { value: "Hello you" } });
    }
    await userEvent.click(await tab(/^LinkedIn/));
    files.store();
    release();
    await vi.waitFor(async () => expect(await db.blobs.count()).toBeGreaterThan(0));
    await inOrder(async () => {});
  }
  const media_ids = [expect.any(String)];
  await vi.waitFor(async () => {
    const post = await storedPost(id);
    expect(post?.segments).toMatchObject([{ text: "Hello you", media_ids }]);
    // It had the shared one before, with its image.
    expect(post?.variants[x]?.segments).toMatchObject([
      { text: "Hello you", media_ids: [expect.any(String), expect.any(String)] },
    ]);
  });
});

test("a file can be the first thing in a draft, and in the text of a channel", async () => {
  await receive("channel", X);
  const id = newId();
  show(`/drafts/${id}`);
  await screen.findByRole("textbox", { name: "Text" });
  pasteImage();
  await screen.findByLabelText("Alt text");
  const [image] = (await storedPost(id))?.segments ?? [];
  expect(image).toMatchObject({ text: "", media_ids: [expect.any(String)] });

  await userEvent.click(await screen.findByRole("checkbox", { name: "X Acme" }));
  await userEvent.click(await tab(/^X/));
  pasteImage();
  await vi.waitFor(async () => {
    const post = await storedPost(id);
    expect(Object.values(post?.variants ?? {})).toMatchObject([
      { segments: [{ media_ids: [...(image?.media_ids ?? []), expect.any(String)] }] },
    ]);
    expect(post?.segments).toEqual([image]);
  });
});

const NOT_ADDED = /^The files were not added, because the post that they were for was gone/;

test("a file does not bring back the post of the thread that it was for", async () => {
  const { id } = await open("Hello");
  const files = holdFiles();
  await addPostWithFile();
  await screen.findByText("Adding files…");
  await userEvent.click(await button("Remove post 2"));
  files.store();
  await screen.findByText(NOT_ADDED);
  await inOrder(async () => {});
  await expectTexts(id, ["Hello"]);
  expect(screen.queryByLabelText("Alt text")).toBeNull();
  await userEvent.click(await button("Undo"));
  await expectTexts(id, ["Hello", "More"]);
});

test.each([false, true])(
  "says so if another device takes away the text that a file is for (tab is open: %s)",
  async (isOpen) => {
    const { id, channels } = await open("Hello", X);
    const [x = ""] = channels;
    const withText = async (segments: Segment[] | null) => {
      const post = (await storedPost(id)) as Post;
      const variants = { [x]: { ...post.variants[x], segments } as Variant };
      await act(() => receive("post", { ...post, variants }, id));
    };
    await withText([segment("Hello X")]);
    await userEvent.click(await tab(/^X/));
    expect(textbox().value).toBe("Hello X");
    const files = holdFiles();
    pasteImage();
    await screen.findByText("Adding files…");
    if (!isOpen) {
      await userEvent.click(await tab(/^All/));
    }
    await withText(null);
    files.store();
    await screen.findByText(NOT_ADDED);
    await inOrder(async () => {});
    const post = await storedPost(id);
    expect(post?.segments).toMatchObject([{ text: "Hello", media_ids: [] }]);
    expect(post?.variants[x]?.segments).toBeNull();
  },
);

const WITH_FILE = { text: "More", media_ids: [expect.any(String)] };

test("a file stores the post of the thread that could not be stored before it", async () => {
  const { id } = await open("Hello");
  const put = vi.spyOn(db.rows, "put").mockRejectedValue(new Error("Quota exceeded"));
  const files = holdFiles();
  await addPostWithFile();
  await screen.findByText(/^Your last change is not saved/);
  put.mockRestore();
  files.store();
  await vi.waitFor(async () =>
    expect((await storedPost(id))?.segments).toMatchObject([{ text: "Hello" }, WITH_FILE]),
  );
});

test("the undo of a removal brings a file back that was on its way", async () => {
  const { id } = await open("Hello");
  const release = pause();
  const files = holdFiles();
  await addPostWithFile();
  await addHeld(files);
  await userEvent.click(await button("Remove post 2"));
  await userEvent.click(await button("Undo"));
  release();
  await screen.findByLabelText("Alt text");
  expect((await storedPost(id))?.segments).toMatchObject([{ text: "Hello" }, WITH_FILE]);
  expect(await db.blobs.count()).toBe(1);
});

test("a file that cannot be stored keeps the post back only until the user knows it", async () => {
  await open("Hello", X);
  const files = holdFiles();
  pasteImage();
  await userEvent.click(await tab(/^X/));
  const submit = await button("Publish now on X");
  await userEvent.click(submit);
  await screen.findByText(/^This was not published, because not all files were in the post yet/);
  files.fail(new Error("Private window"));
  await screen.findByText(/^This browser cannot store files.*Private window/);
  await userEvent.click(submit);
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
});

test("a deletion tells the server which texts of the channels were seen", async () => {
  const { id, channels } = await open("Hello", X);
  await userEvent.click(await tab(/^X/));
  await userEvent.type(textbox(), "!");
  await tab(/^XOwn text/);
  await userEvent.click(await button("Delete"));
  await inOrder(async () => {});
  const last = (await db.outbox.toArray()).at(-1);
  expect(last?.change).toMatchObject({
    type: "delete_post",
    post: id,
    variants: { [channels[0] ?? ""]: [{ text: "Hello!" }] },
  });
});

test("the arrow keys go through the tabs", async () => {
  await open("Hello", X, LINKEDIN);
  await userEvent.click(await tab(/^All/));
  await userEvent.keyboard("{ArrowRight}");
  expect(document.activeElement).toBe(await tab(/^X/));
  await userEvent.keyboard("{ArrowLeft}{ArrowLeft}");
  expect(document.activeElement).toBe(await tab(/^LinkedIn/));
  expect((await tab(/^LinkedIn/)).getAttribute("aria-selected")).toBe("true");
  await userEvent.keyboard("{Home}");
  expect(document.activeElement).toBe(await tab(/^All/));
  await userEvent.keyboard("{End}");
  expect(document.activeElement).toBe(await tab(/^LinkedIn/));
  // This one is for the browser, which goes back to the last page.
  expect(fireEvent.keyDown(await tab(/^LinkedIn/), { key: "ArrowLeft", altKey: true })).toBe(true);
  expect(document.activeElement).toBe(await tab(/^LinkedIn/));
});

test("the keyboard brings the whole channel into view", async () => {
  await open("Hello", X, LINKEDIN);
  const channel = await screen.findByRole("checkbox", { name: /^LinkedIn/ });
  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  await userEvent.click(await screen.findByRole("checkbox", { name: /^X/ }));
  await userEvent.tab({ shift: true });
  expect(document.activeElement).toBe(channel);
  expect(scroll.mock.contexts.at(-1)).toBe(channel.closest("label"));
  expect(scroll).toHaveBeenLastCalledWith({ block: "nearest", inline: "nearest" });
});

test("a problem opens a tab that is out of sight, and brings it into view", async () => {
  // On a narrow screen, the open tab is where jsdom would not put it.
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const isTab = this.getAttribute("role") === "tab" && this.textContent?.startsWith("Pinterest");
    return isTab ? new DOMRect(600, 0, 100, 50) : new DOMRect(0, 0, 390, 50);
  });
  await open("Hello", X, PINTEREST);
  const tabs = await screen.findByRole("tablist");
  expect(tabs.scrollLeft).toBe(0);
  await userEvent.click(await button(/^Pinterest \(Acme\): Set the board/));
  expect(tabs.scrollLeft).toBe(310);
});

test("counts for the channel with the least room, and marks what is too much", async () => {
  await open(`${"a".repeat(280)}too much`, X, LINKEDIN);
  await screen.findByText("8 too many for X");
  expect((await tab(/^X/)).textContent).toContain("8 too many");
  expect((await tab(/^LinkedIn/)).textContent).toContain("2,712 left");
  expect(document.querySelector(".overflow mark")?.textContent).toBe("too much");
});

/** Checks the texts of a post, or of one channel of it, as they are stored. */
function expectTexts(id: string, texts: string[], channel?: string) {
  return vi.waitFor(async () => {
    const post = await storedPost(id);
    const segments = channel ? post?.variants[channel]?.segments : post?.segments;
    expect(segments?.map(({ text }) => text)).toEqual(texts);
  });
}

const SPLIT = "Split into posts";
const [ONE, TWO, THREE] = ["One", "Two", "Three"].map(
  (word) => `${word} pigs.${" Oink!".repeat(30)}`,
);
const LONG = `${ONE}\n\n${TWO}\n\n${THREE}`;

test("splits a text that is too long into posts that fit, and puts them together again", async () => {
  const { id } = await open(ONE as string, MASTODON, BLUESKY);
  const media = await receive("media", storedImage());
  const [first] = (await storedPost(id))?.segments ?? [];
  const rest = segment("The end");
  await act(() => savePost(db, id, [], [{ ...first, media_ids: [media] } as Segment, rest]));
  const field = await screen.findByRole("textbox", { name: "Text of post 1" });
  expect(screen.queryByRole("button", { name: SPLIT })).toBeNull();
  fireEvent.change(field, { target: { value: LONG } });
  await userEvent.click(await button(SPLIT));
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "Post 1 of 4" }));
  expect(screen.queryByRole("button", { name: SPLIT })).toBeNull();
  await screen.findByText("Split into 3 posts");
  await expectTexts(id, [ONE, TWO, THREE, "The end"] as string[]);
  const segments = (await storedPost(id))?.segments;
  expect(segments?.map(({ media_ids }) => media_ids)).toEqual([[media], [], [], []]);
  expect(segments?.[0]?.id).toBe(first?.id);

  await userEvent.type(screen.getByRole("textbox", { name: "Text of post 2" }), " And more.");
  await userEvent.click(await button("Undo"));
  await expectTexts(id, [`${ONE}\n\n${TWO} And more.\n\n${THREE}`, "The end"]);
  expect((await storedPost(id))?.segments[0]).toMatchObject({ id: first?.id, media_ids: [media] });
  expect(document.activeElement).toBe(await screen.findByRole("region", { name: "Post 1 of 2" }));
});

test.each([false, true])(
  "an undo of a split comes before what is written after it, also on a slow device (tab left: %s)",
  async (hasLeft) => {
    const { id } = await open(LONG, BLUESKY);
    await userEvent.click(await button(SPLIT));
    await expectTexts(id, [ONE, TWO, THREE] as string[]);
    if (hasLeft) {
      await userEvent.click(await tab(/^Bluesky/));
      await userEvent.click(await tab(/^All/));
    }
    const release = pause();
    await userEvent.click(await button("Undo"));
    await vi.waitFor(() => expect(textbox().value).toBe(LONG));
    await userEvent.type(textbox(), " The end.");
    release();
    await expectTexts(id, [`${LONG} The end.`]);
  },
);

test("the undo of a split keeps a file that is on its way", async () => {
  const { id } = await open(LONG, BLUESKY);
  const release = pause();
  await userEvent.click(await button(SPLIT));
  const files = holdFiles();
  pasteImage(screen.getByRole("textbox", { name: "Text of post 2" }));
  await addHeld(files);
  await userEvent.click(await button("Undo"));
  release();
  await screen.findByLabelText("Alt text");
  expect((await storedPost(id))?.segments).toMatchObject([
    { text: LONG, media_ids: [expect.any(String)] },
  ]);
});

test("undoing a split with the keyboard leads to the post that stays", async () => {
  const { id } = await open(LONG, BLUESKY);
  await userEvent.click(await button(SPLIT));
  await userEvent.click(await button("Remove post 1"));
  await expectTexts(id, [TWO, THREE] as string[]);
  await userEvent.keyboard("{Control>}z{/Control}");
  await expectTexts(id, [ONE, TWO, THREE] as string[]);
  await vi.waitFor(() => expect(screen.queryByText("Post 1 removed from the thread")).toBeNull());
  await userEvent.keyboard("{Control>}z{/Control}");
  await expectTexts(id, [LONG]);
  expect(document.activeElement).toBe(await screen.findByRole("region", { name: "Post" }));
});

test("a split can be undone from another tab", async () => {
  const { id } = await open(LONG, BLUESKY);
  await userEvent.click(await button(SPLIT));
  await expectTexts(id, [ONE, TWO, THREE] as string[]);
  await userEvent.click(await tab(/^Bluesky/));
  await userEvent.click(await button("Undo"));
  await expectTexts(id, [LONG]);
});

test("an undo of a split that could not be stored leaves the page and the data alike", async () => {
  const { id } = await open(LONG, BLUESKY);
  const put = vi.spyOn(db.rows, "put").mockRejectedValue(new Error("Quota exceeded"));
  await userEvent.click(await button(SPLIT));
  await screen.findByText(/^Your last change is not saved/);
  await userEvent.click(await button("Undo"));
  await vi.waitFor(() => expect(textbox().value).toBe(LONG));
  await expectTexts(id, [LONG]);

  // What was written since then is not lost, once there is room for it.
  await userEvent.click(await button(SPLIT));
  fireEvent.change(screen.getByRole("textbox", { name: "Text of post 3" }), {
    target: { value: `${THREE} The end.` },
  });
  await inOrder(async () => {});
  await expectTexts(id, [LONG]);
  put.mockRestore();
  await userEvent.click(await button("Undo"));
  await vi.waitFor(() => expect(textbox().value).toBe(`${LONG} The end.`));
  await expectTexts(id, [`${LONG} The end.`]);
  expect(screen.queryByText(/^Your last change is not saved/)).toBeNull();
});

test("only offers to split a text where every channel takes a thread", async () => {
  const { id, channels } = await open(LONG, DEVTO, BLUESKY);
  await screen.findByText(
    "Not every channel takes a thread. To split this text, open the tab of Bluesky (Bakery).",
  );
  expect(screen.queryByRole("button", { name: SPLIT })).toBeNull();
  await userEvent.click(await tab(/^Bluesky/));
  await userEvent.click(await button(SPLIT));
  await expectTexts(id, [ONE, TWO, THREE] as string[], channels[1]);
  await expectTexts(id, [LONG]);
  await userEvent.click(await button("Undo"));
  await expectTexts(id, [LONG], channels[1]);
});

test("names a channel where a split helps, in any order and for any reason", async () => {
  const hint = async () =>
    (await screen.findByText(/^Not every channel takes a thread/)).textContent;
  // Both have the same limit, but only Mastodon takes a thread.
  await open(`${LONG} The end.`, PINTEREST, { ...MASTODON, text_limit: 500 });
  expect(await hint()).toContain("Mastodon (Bakery)");
  cleanup();
  // The same platform in two services.
  const linkedin = { platform: "linkedin", name: "Acme" };
  await open(
    "word ".repeat(700),
    channelLike(linkedin),
    channelLike({ ...linkedin, service: "postiz" }),
  );
  expect(await hint()).toContain("LinkedIn (Acme, via Postiz)");
  cleanup();
  // Bluesky has room for 300 characters, but not for the bytes of these. Pinterest has less room left.
  await open("👩‍👩‍👧‍👦".repeat(200), PINTEREST, BLUESKY);
  expect(await hint()).toContain("Bluesky (Bakery)");
  cleanup();
  // No channel that needs it takes a thread.
  await open("word ".repeat(110), PINTEREST, TELEGRAM);
  await screen.findByText(/too many for Pinterest$/);
  expect(screen.queryByText(/takes a thread/)).toBeNull();
});

test("says so if a text cannot be split", async () => {
  const { id } = await open("Hello", BLUESKY);
  // Only one word fits into each post here.
  const text = `${"a".repeat(151)} `.repeat(110).trim();
  fireEvent.change(textbox(), { target: { value: text } });
  await userEvent.click(await button(SPLIT));
  await screen.findByText(
    "This text cannot be split: the thread would have more than 100 posts, or a link, a mention or a hashtag does not fit into one.",
  );
  await expectTexts(id, [text]);
});

test("a browser in another language groups the digits like the problems do", async () => {
  const format = Number.prototype.toLocaleString;
  vi.spyOn(Number.prototype, "toLocaleString").mockImplementation(function (
    this: number,
    locale = "de",
  ) {
    return format.call(this, locale);
  });
  await open("a".repeat(2_016), X, LINKEDIN);
  await screen.findByText("1,736 too many for X");
  await screen.findByText(/2,016 \/ 280/);
  expect((await tab(/^X/)).textContent).toContain("1,736 too many");
  expect((await tab(/^LinkedIn/)).textContent).toContain("984 left");
  await screen.findByText(/1,736 characters over the limit/);
});

test("a problem leads to its place, and nothing is published before it is solved", async () => {
  await open("Hello", X, PINTEREST);
  await userEvent.click(await button("Publish now on 2 channels"));
  expect(document.activeElement?.textContent).toBe("Before you can publish");
  expect(await published()).toEqual([]);

  await userEvent.click(await button(/^Pinterest \(Acme\): Set the board/));
  expect((await tab(/^Pinterest/)).getAttribute("aria-selected")).toBe("true");
  const board = screen.getByLabelText("Board");
  expect(document.activeElement).toBe(board);
  await userEvent.selectOptions(board, "Ideas");
  await vi.waitFor(() => expect(screen.queryByText(/Set the board/)).toBeNull());
});

test("a problem with a video leads to the button that removes it", async () => {
  const { id } = await open("Hello", X);
  const videos = [newId(), newId()];
  for (const video of videos) {
    await receive("media", { ...storedImage(), mime: "video/mp4", size: 5_000_000_000 }, video);
  }
  const { segments = [] } = (await storedPost(id)) ?? {};
  await act(() =>
    savePost(
      db,
      id,
      segments,
      segments.map((segment) => ({ ...segment, media_ids: videos })),
    ),
  );
  const problems = await screen.findAllByRole("button", { name: /too large/ });
  await userEvent.click(problems.at(-1) as Element);
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Remove video 2" }));
});

test("publishes exactly what is shown, and locks the post until it is out", async () => {
  const { id, channels } = await open("Hello", X);
  await userEvent.click(await button("Publish now on X"));
  await screen.findByRole("heading", { level: 1, name: "Post" });
  await screen.findByText("Waiting to be sent");
  expect(screen.queryByRole("textbox")).toBeNull();
  const [change] = await published();
  expect(change).toMatchObject({
    post: id,
    at: null,
    deliveries: [{ channel: channels[0], segments: [{ text: "Hello", media: [] }] }],
  });

  await userEvent.click(await button("Cancel"));
  await screen.findByRole("textbox", { name: "Text" });
  expect(await published()).toEqual([]);
});

test("a change can be undone until the post goes out, and other things also after that", async () => {
  const other = await receive("post", { ...NO_POST, segments: [segment("Other")] });
  const { id } = await open(LONG, BLUESKY);
  const nav = within(screen.getByRole("navigation"));
  await userEvent.click(nav.getByRole("link", { name: /^Drafts/ }));
  await userEvent.click(await button("Delete draft: Other"));
  await userEvent.click(await screen.findByRole("link", { name: /^One pigs/ }));
  await userEvent.click(await button(SPLIT));
  const notices = () =>
    [...document.querySelectorAll(".notice")].map(({ textContent }) => textContent);
  const both = ["Draft deleted: OtherUndo", "Split into 3 postsUndo"];

  await userEvent.click(await later());
  fireEvent.change(time(), { target: { value: "2020-01-01T09:00" } });
  await userEvent.click(await button("Schedule for Bluesky"));
  await screen.findByText("Choose a time in the future.");
  expect(notices()).toEqual(both);

  await userEvent.click(screen.getByRole("radio", { name: "Now" }));
  const mastodon = await receive("channel", MASTODON);
  await act(() => addChannel(db, id, mastodon, {}));
  await userEvent.click(await button("Publish now on 2 channels"));
  await screen.findByText(/^This was changed since you last looked at it/);
  expect(notices()).toEqual(both);

  await userEvent.click(await button("Publish now on 2 channels"));
  await screen.findAllByText("Waiting to be sent");
  await vi.waitFor(() => expect(notices()).toEqual(both.slice(0, 1)));
  await userEvent.click(await button("Undo"));
  await vi.waitFor(async () => expect((await storedPost(other))?.deleted_at).toBeNull());
});

test("what happens to a draft right after the press on publish can still be undone", async () => {
  await open(LONG, BLUESKY);
  await userEvent.click(await button(SPLIT));
  await screen.findByRole("heading", { name: "Publish" });
  const publish = await button("Publish now on Bluesky");
  const remove = await button("Delete");
  act(() => {
    publish.click();
    remove.click();
  });
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
  await vi.waitFor(() => expect(screen.queryByText("Split into 3 posts")).toBeNull());
  screen.getByText(/^Draft deleted/);
  await button("Undo");
});

test("the user hears that a change before the press on publish did not work", async () => {
  await open("Hello", X);
  await userEvent.click(await tab(/^X/));
  await userEvent.type(textbox(), " X");
  await tab(/^X.*Own text/);
  const release = pause();
  vi.spyOn(db.rows, "put").mockRejectedValueOnce(new Error("Out of space"));
  await userEvent.click(await button("Use shared text"));
  await userEvent.click(await button("Publish now on X"));
  release();
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
  await screen.findByText(/^That did not work.*Out of space/);
});

const later = () => screen.findByRole<HTMLInputElement>("radio", { name: "Later" });
const time = () => screen.getByLabelText<HTMLInputElement>("Date and time");
const inSeconds = (time: string) => new Date(time).getTime() / 1000;

test("a post that was taken back starts with the time that it had", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  expect((await later()).checked).toBe(false);
  // Another device did that while the page was open here.
  const back = { post: id, state: "canceled", content: content("Hello") } as const;
  const [first, second] = ["2098-05-01T08:00", "2099-05-01T08:00"].map(inSeconds) as [
    number,
    number,
  ];
  await act(async () => {
    const [x, linkedin] = channels;
    const last = { ...back, channel: x, requested_at: 2, due_at: second };
    await receive("delivery", deliveryLike(last));
    await receive(
      "delivery",
      deliveryLike({ ...back, channel: linkedin, requested_at: 1, due_at: first }),
    );
  });
  await button("Schedule for 2 channels");
  expect((await later()).checked).toBe(true);
  expect(time().value).toBe("2099-05-01T08:00");

  // What the user chooses here stays, whatever arrives.
  await userEvent.click(await screen.findByRole("radio", { name: "Now" }));
  const other = { ...back, channel: channels[0], requested_at: 3, due_at: first };
  await act(() => receive("delivery", deliveryLike(other)));
  await userEvent.type(textbox(), "!");
  await button("Publish now on 2 channels");
  await userEvent.click(await later());
  fireEvent.change(time(), { target: { value: "2097-05-01T08:00" } });
  await userEvent.click(await screen.findByRole("radio", { name: "Now" }));
  await userEvent.click(await later());
  expect(time().value).toBe("2097-05-01T08:00");
});

test("a time that has passed is not offered again", async () => {
  const { id, channels } = await open("Hello", X);
  const failed = { post: id, channel: channels[0], state: "failed", due_at: now() - 60 } as const;
  await act(() => receive("delivery", deliveryLike(failed)));
  await screen.findByText("Not published");
  await button("Publish now on X");
});

test("what the user has chosen stays while another device publishes the post", async () => {
  const { id, channels } = await open("Hello", X);
  const other = { post: id, channel: channels[0], request: newId(), requested_at: 1 };
  await userEvent.click(await later());
  fireEvent.change(time(), { target: { value: "2099-05-01T08:00" } });
  const due_at = inSeconds("2098-05-01T08:00");
  const row = await act(() => receive("delivery", deliveryLike({ ...other, due_at })));
  await screen.findByRole("heading", { level: 1, name: "Scheduled post" });
  await act(() => receive("delivery", deliveryLike({ ...other, due_at, state: "canceled" }), row));
  await button("Schedule for X");
  expect(time().value).toBe("2099-05-01T08:00");
});

test("a post for later does not become one for now by itself", async () => {
  const { id, channels } = await open("Hello", X);
  const own = { post: id, channel: channels[0] };
  const due_at = inSeconds("2099-05-01T08:00");
  const back = deliveryLike({ ...own, state: "canceled", requested_at: 1, due_at });
  const row = await act(() => receive("delivery", back));
  await button("Schedule for X");
  const failed = deliveryLike({ ...own, state: "failed", requested_at: 2 });
  await act(() => receive("delivery", failed, row));
  await screen.findByText("Not published");
  await button("Schedule for X");
  expect(time().value).toBe("2099-05-01T08:00");
});

test("a post that missed its time gets another one that is still ahead", async () => {
  const { id, channels } = await open("Hello", X);
  await userEvent.click(await later());
  await userEvent.click(await button("Schedule for X"));
  const [change] = await published();
  const { id: request, at: due_at = null } = change as Publish & { id: string };
  await sendAll();
  vi.useFakeTimers({ toFake: ["Date"], now: Date.now() + 86_400_000 });
  try {
    const missed = { post: id, channel: channels[0], request, due_at, state: "failed" } as const;
    await act(() => receive("delivery", deliveryLike(missed)));
    await screen.findByText("Not published");
    await button("Schedule for X");
    expect(inSeconds(time().value)).toBeGreaterThan(now());
  } finally {
    vi.useRealTimers();
  }
});

test("a time that comes back is exactly the same, and the later request of a second counts", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  const [first, second] = [newId(), newId()].sort();
  const due_at = inSeconds("2099-05-01T08:00") + 42;
  const back = { post: id, state: "canceled", requested_at: 1 } as const;
  await act(async () => {
    const early = { ...back, channel: channels[0], request: first, due_at: due_at - 3600 };
    await receive("delivery", deliveryLike(early));
    await receive(
      "delivery",
      deliveryLike({ ...back, channel: channels[1], request: second, due_at }),
    );
  });
  await userEvent.click(await button("Schedule for 2 channels"));
  await vi.waitFor(async () => expect(await published()).toMatchObject([{ at: due_at }]));
});

test("a post that was never sent keeps its time when it is cancelled", async () => {
  await open("Hello", X);
  await userEvent.click(await later());
  fireEvent.change(time(), { target: { value: "2099-05-01T08:00" } });
  await userEvent.click(await button("Schedule for X"));
  await userEvent.click(await button("Cancel"));
  await button("Schedule for X");
  expect(time().value).toBe("2099-05-01T08:00");
});

test("the suggested time is in the future, also if the page is open for a day", async () => {
  await open("Hello", X);
  await later();
  vi.useFakeTimers({ toFake: ["Date"], now: Date.now() + 86_400_000 });
  try {
    await userEvent.click(await later());
    expect(inSeconds(time().value)).toBeGreaterThan(now());
  } finally {
    vi.useRealTimers();
  }
});

test("does not publish what changed after it was shown", async () => {
  const { id } = await open("Hello", X);
  const publish = await button("Publish now on X");
  const post = await storedPost(id);
  await act(async () => {
    await receive("post", { ...NO_POST, ...post, segments: [segment("Other")] }, id);
    // The page could not show it yet.
    publish.click();
  });
  await screen.findByText(/^The post was changed just now/);
  expect(await published()).toEqual([]);

  // The end of a double click is too early to have read it.
  fireEvent.click(publish, { detail: 2 });
  await inOrder(async () => {});
  expect(await published()).toEqual([]);
  await userEvent.click(publish);
  await vi.waitFor(async () =>
    expect(await published()).toMatchObject([{ deliveries: [{ segments: [{ text: "Other" }] }] }]),
  );
});

test("does not publish while the page shows something that could not be stored", async () => {
  await open("Hello", X);
  vi.spyOn(db.rows, "put").mockRejectedValueOnce(new Error("Quota exceeded"));
  await userEvent.type(textbox(), "!");
  await screen.findByText(/^Your last change is not saved/);
  await userEvent.click(await button("Publish now on X"));
  await screen.findByText(/^This was not published, because this browser could not store/);
  expect(await published()).toEqual([]);

  await userEvent.type(textbox(), "!");
  await vi.waitFor(() => expect(screen.queryByText(/^Your last change is not saved/)).toBeNull());
  await userEvent.click(await button("Publish now on X"));
  await screen.findByText("Waiting to be sent");
  expect(await published()).toMatchObject([{ deliveries: [{ segments: [{ text: "Hello!!" }] }] }]);
});

test("does not publish after a change was lost, until the user knows it", async () => {
  await open("Hello", X);
  await userEvent.click(await tab(/^X/));
  const release = pause();
  vi.spyOn(db.rows, "put").mockRejectedValueOnce(new Error("Quota exceeded"));
  await userEvent.type(textbox(), "!");
  await userEvent.click(await tab(/^All/));
  await userEvent.type(textbox(), "?");
  const releasePublish = pause();
  await userEvent.click(await button("Publish now on X"));
  release();
  // The user did not know it when they pressed "Publish".
  await userEvent.click(await button("Dismiss"));
  releasePublish();
  await screen.findByText(/^This was not published, because this browser could not store/);
  expect(await published()).toEqual([]);

  await vi.waitFor(() => expect(screen.queryByRole("button", { name: "Dismiss" })).toBeNull());
  await userEvent.click(await button("Publish now on X"));
  await screen.findByText("Waiting to be sent");
  expect(await published()).toMatchObject([{ deliveries: [{ segments: [{ text: "Hello?" }] }] }]);
});

test("does not publish if a change is lost after the user dismissed another one", async () => {
  await open("Hello", X);
  const put = vi.spyOn(db.rows, "put").mockRejectedValue(new Error("Quota exceeded"));
  await userEvent.click(await tab(/^X/));
  await userEvent.type(textbox(), "!");
  await screen.findByText(/^Your last change is not saved/);
  await userEvent.click(await tab(/^All/));
  await screen.findByRole("heading", { name: "1 change was not saved" });
  await userEvent.click(await tab(/^X/));
  const release = pause();
  await userEvent.type(textbox(), "?");
  await userEvent.click(await tab(/^All/));
  await userEvent.click(await button("Dismiss"));
  await userEvent.click(await button("Publish now on X"));
  release();
  await screen.findByText(/^This was not published, because this browser could not store/);
  screen.getByRole("heading", { name: "1 change was not saved" });
  put.mockRestore();
  expect(await published()).toEqual([]);
});

test("tries again to store a setting, also if it is the same number", async () => {
  const schema = { properties: { days: { type: "integer" } }, required: ["days"] };
  const { id, channels } = await open("Hello", { ...X, service: "postiz", schema });
  await userEvent.click(await tab(/^X/));
  const field = await screen.findByRole("spinbutton");
  vi.spyOn(db.rows, "put").mockRejectedValueOnce(new Error("Quota exceeded"));
  fireEvent.change(field, { target: { value: "1" } });
  await screen.findByText(/^Your last change is not saved/);
  fireEvent.change(field, { target: { value: "01" } });
  await vi.waitFor(async () =>
    expect((await storedPost(id))?.variants[channels[0] ?? ""]?.settings).toEqual({ days: 1 }),
  );
});

test("does not publish a text or a setting that only another device has shown", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  const [x = "", linkedin = ""] = channels;
  const change = async (channel: string, variant: Partial<Variant>) => {
    const post = (await storedPost(id)) ?? NO_POST;
    const all = { segments: null, settings: {}, reminder: null, ...variant };
    const variants = { ...post.variants, [channel]: all };
    await act(() => receive("post", { ...post, variants }, id));
  };
  await change(x, { segments: [segment("From the laptop")] });
  // The page says so, but the user can overlook it.
  await tab(/^X.*Own text/);
  await userEvent.click(await button("Publish now on 2 channels"));
  await screen.findByText(/^This was changed since you last looked at it/);
  expect((await tab(/^X/)).getAttribute("aria-selected")).toBe("true");
  expect(document.activeElement).toBe(await tab(/^X/));
  expect(textbox().value).toBe("From the laptop");

  await change(linkedin, { settings: { linkAttachment: { url: "https://pigs.example" } } });
  await userEvent.click(await button("Publish now on 2 channels"));
  await vi.waitFor(async () =>
    expect((await tab(/^LinkedIn/)).getAttribute("aria-selected")).toBe("true"),
  );
  expect(await published()).toEqual([]);
  await userEvent.click(await button("Publish now on 2 channels"));
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
});

test.each<[string, Partial<Variant>]>([
  ["the text", { segments: [segment("From the laptop")] }],
  ["the settings", { settings: { linkAttachment: { url: "https://pigs.example" } } }],
])("does not publish %s of a channel that another device has added", async (_, own) => {
  const { id } = await open("Hello", X);
  const linkedin = await receive("channel", LINKEDIN);
  const post = (await storedPost(id)) ?? NO_POST;
  const channels = [...post.channels, linkedin];
  const variants = { [linkedin]: { segments: null, settings: {}, reminder: null, ...own } };
  await act(() => receive("post", { ...post, channels, variants }, id));
  await userEvent.click(await button("Publish now on 2 channels"));
  await screen.findByText(/^This was changed since you last looked at it/);
  expect((await tab(/^LinkedIn/)).getAttribute("aria-selected")).toBe("true");
  expect(await published()).toEqual([]);
});

test("the user looks at the settings that an agent chose, also if they are the usual ones", async () => {
  const facebook = await receive("channel", channelLike({ platform: "facebook" }));
  const variants = { [facebook]: { segments: null, settings: { type: "post" }, reminder: null } };
  const post = { ...NO_POST, segments: [segment("Hello")], channels: [facebook], variants };
  show(`/drafts/${await receive("post", { ...post, origin: "Writer" })}`);
  await userEvent.click(await button("Publish now on Facebook"));
  await screen.findByText(/^You have not looked at this version yet/);
  expect(await published()).toEqual([]);
  await userEvent.click(await button("Publish now on Facebook"));
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
});

test("does not publish to a channel that the user did not see here", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  const [x = "", linkedin = ""] = channels;
  const mastodon = await receive("channel", channelLike({ platform: "mastodon" }));
  const change = async (change: Partial<Post>) => {
    const post = (await storedPost(id)) ?? NO_POST;
    await act(() => receive("post", { ...post, ...change }, id));
  };
  const own = { segments: [segment("For X")], settings: {}, reminder: null };
  await change({ variants: { [x]: own } });
  await userEvent.click(await tab(/^X/));

  // The user looks at the text for X, and the number of channels stays the same.
  await change({ channels: [x, mastodon] });
  await userEvent.click(await button("Publish now on 2 channels"));
  await screen.findByText(/^This was changed since you last looked at it/);
  expect((await tab(/^Mastodon/)).getAttribute("aria-selected")).toBe("true");
  expect(textbox().value).toBe("Hello");

  // Back to one that was there, with a text that was not.
  await userEvent.click(await tab(/^X/));
  await change({ channels: [x, linkedin], segments: [segment("Hidden")] });
  await userEvent.click(await button("Publish now on 2 channels"));
  await vi.waitFor(async () =>
    expect((await tab(/^LinkedIn/)).getAttribute("aria-selected")).toBe("true"),
  );
  expect(await published()).toEqual([]);
  await userEvent.click(await button("Publish now on 2 channels"));
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
});

test("a channel that the user took out does not come back unseen", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  const [x = "", linkedin = ""] = channels;
  const mastodon = await receive("channel", channelLike({ platform: "mastodon" }));
  await userEvent.click(await screen.findByRole("checkbox", { name: /^LinkedIn/ }));
  await userEvent.click(await screen.findByRole("checkbox", { name: /^Mastodon/ }));
  await vi.waitFor(async () => expect((await storedPost(id))?.channels).toEqual([x, mastodon]));
  await sendAll();
  const post = (await storedPost(id)) ?? NO_POST;
  await act(() => receive("post", { ...post, channels: [x, linkedin] }, id));
  await userEvent.click(await button("Publish now on 2 channels"));
  await screen.findByText(/^This was changed since you last looked at it/);
  expect((await tab(/^LinkedIn/)).getAttribute("aria-selected")).toBe("true");
  expect(await published()).toEqual([]);
});

test("the user can take a channel out and choose it again", async () => {
  await open("Hello", X, channelLike({ platform: "facebook" }));
  await userEvent.click(await tab(/^X/));
  const facebook = await screen.findByRole("checkbox", { name: "Facebook Acme" });
  await userEvent.click(facebook);
  await button("Publish now on X");
  await userEvent.click(facebook);
  await userEvent.click(await button("Publish now on 2 channels"));
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
});

test("what a channel starts with does not have to be looked at", async () => {
  await open("Hello", X);
  await act(() => receive("channel", channelLike({ platform: "facebook" })));
  // The user saw the shared text, and goes on in another tab.
  await userEvent.click(await tab(/^X/));
  await userEvent.click(await screen.findByRole("checkbox", { name: "Facebook Acme" }));
  await userEvent.click(await button("Publish now on 2 channels"));
  await vi.waitFor(async () =>
    expect(await published()).toMatchObject([
      { deliveries: [{ settings: {} }, { settings: { type: "post" } }] },
    ]),
  );
});

test("a change that arrives while the user leaves a tab was not seen", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  await userEvent.click(await tab(/^X/));
  const all = await tab(/^All/);
  const post = (await storedPost(id)) ?? NO_POST;
  const own = { segments: [segment("From the laptop")], settings: {}, reminder: null };
  await act(async () => {
    await receive("post", { ...post, variants: { [channels[0] ?? ""]: own } }, id);
    // The page could not show it yet.
    all.click();
  });
  await tab(/^X.*Own text/);
  await userEvent.click(await button("Publish now on 2 channels"));
  await screen.findByText(/^This was changed since you last looked at it/);
  expect(textbox().value).toBe("From the laptop");
  expect(await published()).toEqual([]);
});

test("what the user changes themselves was seen", async () => {
  await open("Hello", X, LINKEDIN);
  await userEvent.click(await tab(/^X/));
  const all = await tab(/^All/);
  act(() => {
    fireEvent.change(textbox(), { target: { value: "Hello X" } });
    // The page does not have the last words from the database yet.
    all.click();
  });
  await userEvent.type(textbox(), " all");
  await tab(/^LinkedIn2,991 left/);
  await userEvent.click(await button("Publish now on 2 channels"));
  await vi.waitFor(async () =>
    expect(await published()).toMatchObject([
      {
        deliveries: [{ segments: [{ text: "Hello X" }] }, { segments: [{ text: "Hello all" }] }],
      },
    ]),
  );
});

test("what the user typed stays seen when the server answers before the page shows it", async () => {
  await open("Hello", X, LINKEDIN);
  await userEvent.click(await tab(/^X/));
  const all = await tab(/^All/);
  await act(async () => {
    fireEvent.change(textbox(), { target: { value: "Hello X" } });
    await inOrder(async () => {});
    await sendAll();
    all.click();
  });
  await tab(/^X.*Own text/);
  await userEvent.click(await button("Publish now on 2 channels"));
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
});

test("what the user typed is seen before Piggy looks for what is not", async () => {
  await open("Hello", X, LINKEDIN);
  await userEvent.click(await tab(/^X/));
  const all = await tab(/^All/);
  let goOn = () => {};
  await act(async () => {
    fireEvent.change(textbox(), { target: { value: "Hello X" } });
    // On a slow phone, much can wait between the two.
    inOrder(() => new Promise<void>((resolve) => (goOn = resolve)));
    all.click();
  });
  await tab(/^X.*Own text/);
  await userEvent.click(await button("Publish now on 2 channels"));
  goOn();
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
});

const LINK = { linkAttachment: { url: "https://pigs.example" } };

test.each<[string, () => Promise<() => unknown>]>([
  [
    "a text that is too long",
    async () => {
      await open("Hello", X);
      return () => fireEvent.change(textbox(), { target: { value: "a".repeat(281) } });
    },
  ],
  [
    "without an image that was refused",
    async () => {
      const { id } = await open("Hello", X);
      const media = newId();
      const file = new File(["bytes"], "pig.png", { type: "image/png" });
      await db.blobs.put({ id: media, blob: file, name: file.name });
      const segments = (await storedPost(id))?.segments ?? [];
      const withImage = segments.map((one) => ({ ...one, media_ids: [media] }));
      await act(() => savePost(db, id, segments, withImage));
      await button("Remove image");
      return () => refuseUpload(db, media, "It is broken.");
    },
  ],
  [
    "to a channel that was taken out",
    async () => {
      await open("Hello", X, LINKEDIN);
      const linkedin = await screen.findByRole("checkbox", { name: /^LinkedIn/ });
      return () => linkedin.click();
    },
  ],
  [
    "the shared text again",
    async () => {
      const { id, channels } = await open("Hello", X);
      const own = { segments: [segment("For X")], settings: {}, reminder: null };
      const post = (await storedPost(id)) ?? NO_POST;
      await act(() => receive("post", { ...post, variants: { [channels[0] ?? ""]: own } }, id));
      await userEvent.click(await tab(/^X.*Own text/));
      const reset = await button("Use shared text");
      return () => reset.click();
    },
  ],
  [
    "a setting that an image has hidden",
    async () => {
      const { id, channels } = await open("Hello", LINKEDIN);
      const image = await receive("media", storedImage("A pig"));
      const segments = [{ ...segment("For LinkedIn"), media_ids: [image] }];
      const own = { segments, settings: LINK, reminder: null };
      const post = (await storedPost(id)) ?? NO_POST;
      await act(() => receive("post", { ...post, variants: { [channels[0] ?? ""]: own } }, id));
      await userEvent.click(await tab(/^LinkedIn.*Own text/));
      const remove = await button("Remove image");
      return () => remove.click();
    },
  ],
])("does not publish %s before the page shows it", async (_, open) => {
  const change = await open();
  const publish = await button(/^Publish now on/);
  await act(async () => {
    change();
    publish.click();
  });
  await screen.findByText(/^The post was changed just now/);
  expect(await published()).toEqual([]);
});

const withPig = (text: string) => [{ ...segment(text), media_ids: ["pig"] }];

test.each<[string, Channel, Partial<Variant>, () => Promise<() => unknown>]>([
  [
    "the shared text",
    LINKEDIN,
    { segments: [segment("For LinkedIn")] },
    async () => {
      const reset = await button("Use shared text");
      return () => reset.click();
    },
  ],
  [
    "a link that an image has hidden",
    LINKEDIN,
    { segments: withPig("For LinkedIn"), settings: LINK },
    async () => {
      const remove = await button("Remove image");
      return () => remove.click();
    },
  ],
  [
    "an offer that the type of the post has hidden",
    channelLike({ platform: "googlebusiness" }),
    {
      segments: [segment("For Google")],
      settings: {
        type: "whats_new",
        detailsOffer: {
          title: "Free pigs",
          startDate: "2099-05-01T08:00:00Z",
          endDate: "2099-05-02T08:00:00Z",
        },
      },
    },
    async () => {
      const type = await screen.findByLabelText(/^Post type/);
      return () => fireEvent.change(type, { target: { value: "offer" } });
    },
  ],
])("does not publish %s if the user left before the tab showed it", async (_, other, own, edit) => {
  const { id, channels } = await open("Hello", X, other);
  const [x = "", channel = ""] = channels;
  await receive("media", storedImage("A pig"), "pig");
  const post = (await storedPost(id)) ?? NO_POST;
  const usual = { segments: null, settings: {}, reminder: null };
  const ofX = { ...usual, segments: [segment("For X")] };
  await act(() =>
    receive("post", { ...post, variants: { [x]: ofX, [channel]: { ...usual, ...own } } }, id),
  );
  const next = await tab(/^X.*Own text/);
  await userEvent.click(next);
  await userEvent.click(await tab(/^(LinkedIn|Google).*Own text/));
  const change = await edit();
  await act(async () => {
    change();
    next.click();
  });
  const publish = await button("Publish now on 2 channels");
  // Until the page has caught up, it only says that the post was changed.
  await vi.waitFor(async () => {
    await userEvent.click(publish);
    screen.getByText(/^This was changed since you last looked at it/);
  });
  expect(await published()).toEqual([]);
});

test("words that another device wrote replace what is in the field", async () => {
  const medium = channelLike({ service: "postiz", platform: "medium" });
  const { id, channels } = await open("Hello", medium);
  await userEvent.click(await tab(/^Medium/));
  const tags = screen.getByLabelText<HTMLInputElement>(/^Tags/);
  await userEvent.type(tags, "pigs, ");
  expect(tags.value).toBe("pigs, ");
  // Everything is stored after this.
  await inOrder(async () => {});
  await sendAll();
  const post = (await storedPost(id)) ?? NO_POST;
  const settings = { tags: [{ value: "cows", label: "cows" }] };
  const variants = { [channels[0] ?? ""]: { segments: null, settings, reminder: null } };
  await act(() => receive("post", { ...post, variants }, id));
  await vi.waitFor(() => expect(tags.value).toBe("cows"));
});

test("an article has what its network wants to know, and goes out like that", async () => {
  const site = channelLike({
    service: "direct",
    platform: "wordpress",
    tools: [{ name: "categories", description: "", params: [] }],
  });
  fetchMock.mockImplementation(async (path) =>
    path.endsWith("/lookup")
      ? Response.json({ output: [{ id: 4, name: "Farm life" }] })
      : session("signed_in"),
  );
  const { channels } = await open("Hello", site, channelLike({ ...MASTODON, platform: "devto" }));
  await userEvent.click(await tab(/^WordPress/));
  screen.getByText(/^The text is Markdown\. The first image is the cover/);
  await userEvent.type(screen.getByLabelText("Title"), "Pigs");
  await userEvent.type(screen.getByLabelText(/^Tags/), "pigs, happy cows");
  await screen.findByRole("option", { name: "Farm life" });
  await userEvent.selectOptions(screen.getByLabelText(/^Categories/), "Farm life");
  await screen.findByRole("button", { name: "Remove Farm life" });

  await userEvent.click(await tab(/^Dev\.to/));
  screen.getByText(/^The text is Markdown\. The first image is the cover/);
  await userEvent.type(screen.getByLabelText("Title"), "Pigs on Dev.to");
  await userEvent.type(screen.getByLabelText(/^Tags/), "pigs");
  // Everything is stored after this.
  await inOrder(async () => {});
  // Nobody can publish without an answer.
  await userEvent.click(await button("Publish now on 2 channels"));
  expect(await published()).toEqual([]);
  await userEvent.selectOptions(screen.getByLabelText("How much of it AI wrote"), "Nothing");
  await inOrder(async () => {});
  await userEvent.click(await button("Publish now on 2 channels"));
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
  const [request] = await published();
  const sent = request?.deliveries.map(({ channel, settings }) => [channel, settings]);
  expect(Object.fromEntries(sent ?? [])).toEqual({
    [channels[0] ?? ""]: { title: "Pigs", tags: ["pigs", "happy cows"], categories: [4] },
    [channels[1] ?? ""]: { title: "Pigs on Dev.to", tags: ["pigs"], ai_disclosure_level: "no_ai" },
  });
});

test("refuses a time that the clocks skip", async () => {
  vi.stubEnv("TZ", "Europe/Berlin");
  try {
    await open("Hello", X);
    await userEvent.click(await screen.findByRole("radio", { name: "Later" }));
    const time = screen.getByLabelText("Date and time");
    fireEvent.change(time, { target: { value: "2099-03-29T02:30" } });
    await userEvent.click(await button("Schedule for X"));
    await screen.findByText(/^The clocks change on that day/);
    expect(await published()).toEqual([]);

    fireEvent.change(time, { target: { value: "2099-03-29T03:30" } });
    await userEvent.click(await button("Schedule for X"));
    await screen.findByText(/^Waiting to be sent, for/);
  } finally {
    vi.unstubAllEnvs();
  }
});

const EVERY_DAY = [1, 2, 3, 4, 5, 6, 7];
const next = () => screen.findByRole<HTMLInputElement>("radio", { name: /^Next free time/ });

/** 9:00 in some days. */
function nineIn(days: number) {
  const date = new Date();
  return new Date(date.getFullYear(), date.getMonth(), date.getDate() + days, 9).getTime() / 1000;
}

async function shows(time: number) {
  await screen.findByRole("radio", { name: `Next free time: ${formatTime(time)}` });
}

/** It is 8 in the morning, and every day at 9:00 is a posting time. */
async function atEight() {
  vi.useFakeTimers({ toFake: ["Date"], now: new Date().setHours(8, 0, 0, 0) });
  onTestFinished(() => {
    vi.useRealTimers();
  });
  await receive("posting_times", { times: { "09:00": EVERY_DAY } }, POSTING_TIMES);
}

test("without posting times, a hint leads to the settings", async () => {
  await open("Hello", X);
  await userEvent.click(await later());
  const hint = () => screen.findByText(/^Do you post at the same times each week/);
  await hint();
  expect(screen.queryByRole("radio", { name: /^Next free time/ })).toBeNull();
  await act(() => savePostingTimes(db, { add: { "09:00": EVERY_DAY } }));
  await next();
  expect(screen.queryByText(/^Do you post at the same times/)).toBeNull();
  await act(() => savePostingTimes(db, { remove: { "09:00": EVERY_DAY } }));
  await userEvent.click(within(await hint()).getByRole("link"));
  await screen.findByRole("heading", { name: "Posting times" });
});

test("a post goes to the next posting time that no other post has", async () => {
  await atEight();
  const other = { due_at: nineIn(0), channel: newId() };
  await receive("delivery", deliveryLike({ ...other, state: "failed" }));
  await receive("delivery", deliveryLike({ ...other, state: "canceled" }));
  const { channels } = await open("Hello", X);
  await shows(nineIn(0));

  // One is at the service, one waits for its turn in Piggy, and one is only in this browser.
  await act(async () => {
    await receive("delivery", deliveryLike({ ...other, due_at: nineIn(0) + 42 }));
    await receive("delivery", deliveryLike({ ...other, state: "pending", due_at: nineIn(1) }));
    const deliveries = [{ channel: newId(), reminder: false, ...content("Other") }];
    await publish(db, newId(), { at: nineIn(2), deliveries });
  });
  await shows(nineIn(3));
  await userEvent.click(await next());
  await userEvent.click(await button("Schedule for X"));
  await screen.findByText(`Waiting to be sent, for ${formatTime(nineIn(3))}`);
  expect((await published()).at(-1)).toMatchObject({
    at: nineIn(3),
    deliveries: [{ channel: channels[0] }],
  });
});

test("a post that is being taken back does not keep its time", async () => {
  await atEight();
  const other = deliveryLike({ due_at: nineIn(0) });
  await receive("delivery", other);
  await open("Hello", X);
  await shows(nineIn(1));
  await act(() => unschedule(db, other.post, [other]));
  await shows(nineIn(0));
});

test("asks again if the time was taken right before the button was pressed", async () => {
  await atEight();
  await open("Hello", X);
  await userEvent.click(await next());
  const schedule = await button("Schedule for X");
  await act(async () => {
    await receive("delivery", deliveryLike({ due_at: nineIn(0) }));
    // The page could not show it yet.
    schedule.click();
  });
  await screen.findByText(`The next free time is now ${formatTime(nineIn(1))}.`, { exact: false });
  expect(await published()).toEqual([]);
  await shows(nineIn(1));
  await userEvent.click(schedule);
  await vi.waitFor(async () => expect(await published()).toMatchObject([{ at: nineIn(1) }]));
});

/** Presses the button. It has to ask about this time instead of using it. */
async function asksAbout(time: number) {
  const before = await published();
  await userEvent.click(await button("Schedule for X"));
  await screen.findByText(`The next free time is now ${formatTime(time)}.`, { exact: false });
  expect(await published()).toEqual(before);
}

test("asks again if the page has shown another time since the user chose it", async () => {
  await atEight();
  await open("Hello", X);
  await shows(nineIn(0));
  await userEvent.click(await next());
  await act(() => receive("delivery", deliveryLike({ due_at: nineIn(0) })));
  await shows(nineIn(1));
  await asksAbout(nineIn(1));

  // The one that it asks about does not have to be free for long.
  await act(() => receive("delivery", deliveryLike({ due_at: nineIn(1) })));
  await shows(nineIn(2));
  await asksAbout(nineIn(2));
  await userEvent.click(await button("Schedule for X"));
  await vi.waitFor(async () => expect(await published()).toMatchObject([{ at: nineIn(2) }]));
});

test("the question about the new time goes away with another choice", async () => {
  await atEight();
  await open("Hello", X);
  await userEvent.click(await next());
  await act(() => receive("delivery", deliveryLike({ due_at: nineIn(0) })));
  await shows(nineIn(1));
  await asksAbout(nineIn(1));
  await userEvent.click(await later());
  expect(screen.queryByText(/^The next free time is now/)).toBeNull();
});

test("asks again if an earlier time has become free", async () => {
  await atEight();
  const other = deliveryLike({ due_at: nineIn(0) });
  await receive("delivery", other);
  await open("Hello", X);
  await shows(nineIn(1));
  await userEvent.click(await next());
  await act(() => unschedule(db, other.post, [other]));
  await shows(nineIn(0));
  await asksAbout(nineIn(0));
  await userEvent.click(await button("Schedule for X"));
  await vi.waitFor(async () => expect(await published()).toMatchObject([{ at: nineIn(0) }]));
});

test.each([
  { shown: "a later time", away: [new Date().getDay() || 7] },
  { shown: "that nothing is free", away: EVERY_DAY },
])("asks again if the chosen time is back while the page shows $shown", async ({ away }) => {
  await atEight();
  await open("Hello", X);
  await shows(nineIn(0));
  await userEvent.click(await next());
  await act(() => savePostingTimes(db, { remove: { "09:00": away } }));
  await vi.waitFor(async () =>
    expect((await next()).labels?.[0]?.textContent).not.toContain(formatTime(nineIn(0))),
  );
  const schedule = await button("Schedule for X");
  await act(async () => {
    await savePostingTimes(db, { add: { "09:00": away } });
    // The page could not show it yet.
    schedule.click();
  });
  await screen.findByText(`The next free time is now ${formatTime(nineIn(0))}.`, { exact: false });
  expect(await published()).toEqual([]);
  await shows(nineIn(0));
  await userEvent.click(schedule);
  await vi.waitFor(async () => expect(await published()).toMatchObject([{ at: nineIn(0) }]));
});

test("the second click of a double click does not accept the new time", async () => {
  await atEight();
  await open("Hello", X);
  await userEvent.click(await next());
  await act(() => receive("delivery", deliveryLike({ due_at: nineIn(0) })));
  await shows(nineIn(1));
  // Slow enough for the answer to the first one.
  await userEvent.setup({ delay: 200 }).dblClick(await button("Schedule for X"));
  await screen.findByText(/^The next free time is now/);
  await inOrder(async () => {});
  expect(await published()).toEqual([]);
  await userEvent.click(await button("Schedule for X"));
  await vi.waitFor(async () => expect(await published()).toMatchObject([{ at: nineIn(1) }]));
});

test("a key that is held down does not accept the new time", async () => {
  await atEight();
  await open("Hello", X);
  await userEvent.click(await next());
  await act(() => receive("delivery", deliveryLike({ due_at: nineIn(0) })));
  await shows(nineIn(1));
  (await button("Schedule for X")).focus();
  await userEvent.setup({ delay: 200 }).keyboard("{Enter>3/}");
  await screen.findByText(/^The next free time is now/);
  await inOrder(async () => {});
  expect(await published()).toEqual([]);
  await userEvent.keyboard("{Enter}");
  await vi.waitFor(async () => expect(await published()).toMatchObject([{ at: nineIn(1) }]));
});

test("asks again if the time has passed while the page was open", async () => {
  await atEight();
  await open("Hello", X);
  await userEvent.click(await next());
  await shows(nineIn(0));
  vi.setSystemTime(nineIn(0) * 1000);
  await userEvent.click(await button("Schedule for X"));
  await screen.findByText(/^The next free time is now/);
  expect(await published()).toEqual([]);
  await shows(nineIn(1));
});

test("a post that was taken back keeps its time, which is free for itself", async () => {
  await atEight();
  const { id, channels } = await open("Hello", X);
  const own = { post: id, channel: channels[0], due_at: nineIn(0) };
  await act(() => receive("delivery", deliveryLike({ ...own, state: "canceled" })));
  await button("Schedule for X");
  expect((await later()).checked).toBe(true);
  expect(inSeconds(time().value)).toBe(nineIn(0));
  await shows(nineIn(0));
  // It is on its way again. That is only in the way of the others.
  await act(() => receive("delivery", deliveryLike({ ...own, channel: newId() })));
  expect(await loadNextFree(db, id)).toBe(nineIn(0));
  expect(await loadNextFree(db, newId())).toBe(nineIn(1));
});

test("nothing goes out at once if the posting times are gone or all taken", async () => {
  await atEight();
  await open("Hello", X);
  await userEvent.click(await next());
  await act(() => savePostingTimes(db, { remove: { "09:00": EVERY_DAY } }));
  await screen.findByRole("radio", { name: /^Next free time: none/ });
  expect((await next()).checked).toBe(true);
  await userEvent.click(await button("Schedule for X"));
  await screen.findByText(/^None of your posting times is free/);
  expect(await published()).toEqual([]);
});

test("tells what the service says about a channel", async () => {
  const paused = channelLike({ note: "This channel is paused in Buffer." });
  const locked = channelLike({ platform: "linkedin", state: "reconnect", note: "It is locked." });
  await open("Hello", paused, locked);
  await screen.findByText("This channel is paused in Buffer.");
  await screen.findByText("It is locked.");
  expect(screen.queryByText(/lost the access/)).toBeNull();
  // Only the second one is in the way.
  await userEvent.click(await screen.findByRole("checkbox", { name: "LinkedIn Acme" }));
  await userEvent.click(await button("Publish now on X"));
  await screen.findByText("Waiting to be sent");
});

test("schedules for a time in the future, and shows the places that are left", async () => {
  await open("Hello", { ...X, slots: { limit: 10, used: 8 } });
  await userEvent.click(await screen.findByRole("radio", { name: "Later" }));
  await screen.findByText("X (Acme): 2 of 10 places for scheduled posts are free.");
  const time = screen.getByLabelText("Date and time");
  await userEvent.clear(time);
  await userEvent.type(time, "2020-01-01T10:00");
  await userEvent.click(await button("Schedule for X"));
  await screen.findByText("Choose a time in the future.");

  await userEvent.clear(time);
  await userEvent.type(time, "2099-01-01T10:00");
  await userEvent.click(await button("Schedule for X"));
  await screen.findByText(/^Waiting to be sent, for .*2099/);
  expect((await published())[0]?.at).toBe(new Date("2099-01-01T10:00").getTime() / 1000);
});

const TIMES = ["2099-01-01T10:00", "2099-01-02T10:00"] as const;
const [OLD_TIME, NEW_TIME] = TIMES.map((time) => new Date(time).getTime() / 1000) as [
  number,
  number,
];
async function openTimeForm() {
  await userEvent.click(await button("Change time"));
  await screen.findByRole("form", { name: "Change time" });
}
const timeForm = () => screen.queryByRole("form", { name: "Change time" });
const radio = (name: string) => screen.getByRole<HTMLInputElement>("radio", { name });

/** Opens a post that Piggy keeps for later on these channels. Returns the delivery on the first one, and its id. */
async function openKept(due_at: number, ...channels: Channel[]) {
  const { id, channels: ids } = await open("Hello", ...channels);
  const kept = { post: id, due_at, check_at: due_at, content: content("Hello") };
  const rows = await act(() =>
    Promise.all(
      ids.map(async (channel) => {
        const delivery = deliveryLike({ ...kept, channel, state: "pending" });
        return { delivery, row: await receive("delivery", delivery) };
      }),
    ),
  );
  const [first] = rows;
  if (!first) {
    throw new Error("A post needs a channel.");
  }
  return first;
}

test("a scheduled post gets another time in one step", async () => {
  const { delivery, row } = await openKept(OLD_TIME, MASTODON);
  await openTimeForm();
  const time = screen.getByLabelText<HTMLInputElement>("Date and time");
  expect(time.value).toBe(TIMES[0]);
  expect(document.activeElement).toBe(radio("Another time"));
  // There is nothing else to press, such as a button that takes the post back.
  expect(screen.queryByRole("button", { name: "Unschedule to edit" })).toBeNull();
  await userEvent.clear(time);
  await userEvent.click(await button("Save"));
  await screen.findByText("Choose a time in the future.");
  await userEvent.type(time, `${TIMES[1]}{Enter}`);
  await screen.findByText(`Being moved to ${formatTime(NEW_TIME)}`);
  expect(timeForm()).toBeNull();
  expect(document.activeElement).toBe(await button("Change time"));
  const [waiting] = await db.outbox.toArray();
  expect(waiting?.change).toMatchObject({
    type: "reschedule",
    at: NEW_TIME,
    deliveries: [{ channel: delivery.channel, request: delivery.request }],
  });

  // The server has it.
  const moved = { ...delivery, request: waiting?.change.id ?? "", due_at: NEW_TIME };
  await act(async () => {
    await db.outbox.clear();
    await receive("delivery", moved, row);
  });
  await screen.findByText(`Scheduled for ${formatTime(NEW_TIME)}`);
});

test("one press fills in a time, and schedules nothing", async () => {
  await open("Hello", X);
  await userEvent.click(await later());
  await userEvent.clear(time());
  await userEvent.click(await button("Schedule for X"));
  await screen.findByText("Choose a time in the future.");
  // The hour begins with the press.
  const pressedAt = Date.now() + 10 * 60_000;
  vi.spyOn(Date, "now").mockReturnValue(pressedAt);
  const inAnHour = await button("In an hour");
  await userEvent.click(inAnHour);
  expect(time().value).toBe(toLocalInput(new Date(pressedAt + 3_600_000)));
  expect(screen.queryByText("Choose a time in the future.")).toBeNull();
  expect(document.activeElement).toBe(inAnHour);
  expect((await later()).checked).toBe(true);
  await inOrder(async () => {});
  expect(await published()).toEqual([]);

  await userEvent.click(await button("Schedule for X"));
  await vi.waitFor(async () => expect(await published()).toHaveLength(1));
  expect((await published())[0]?.at).toBe(Math.floor(pressedAt / 60_000) * 60 + 3600);
});

test("one press also fills in another time for a scheduled post", async () => {
  await openKept(OLD_TIME, MASTODON);
  await openTimeForm();
  await userEvent.clear(time());
  await userEvent.click(await button("Save"));
  await screen.findByText("Choose a time in the future.");
  const tomorrow = offeredTimes(now())[1];
  await userEvent.click(await button(tomorrow?.label ?? ""));
  expect(screen.queryByText("Choose a time in the future.")).toBeNull();
  expect(time().value).toMatch(/T09:00$/);
  expect(await db.outbox.count()).toBe(0);
  await userEvent.click(await button("Save"));
  await screen.findByText(`Being moved to ${formatTime(tomorrow?.time ?? 0)}`);
});

test("a scheduled post goes out now in one step", async () => {
  const { delivery, row } = await openKept(OLD_TIME, MASTODON);
  await openTimeForm();
  await userEvent.clear(time());
  await userEvent.click(await button("Save"));
  await screen.findByText("Choose a time in the future.");
  await userEvent.click(radio("Now"));
  expect(screen.queryByText("Choose a time in the future.")).toBeNull();
  expect(screen.queryByLabelText("Date and time")).toBeNull();
  const press = await button("Publish now on Mastodon");
  // The end of a double click, and a key that is held down.
  fireEvent.click(press, { detail: 2 });
  expect(fireEvent.keyDown(press, { key: "Enter", repeat: true })).toBe(false);
  await inOrder(async () => {});
  expect(await db.outbox.count()).toBe(0);

  await userEvent.dblClick(press);
  await screen.findByText("Waiting to be sent");
  const changes = (await db.outbox.toArray()).map(({ change }) => change);
  expect(changes).toMatchObject([
    {
      type: "reschedule",
      at: null,
      deliveries: [{ channel: delivery.channel, request: delivery.request }],
    },
  ]);
  expect(screen.queryByRole("button", { name: "Change time" })).toBeNull();
  const heading = screen.getByRole("heading", { level: 1, name: "Post" });
  await vi.waitFor(() => expect(document.activeElement).toBe(heading));
  const { id: request } = changes[0] as { id: string };
  const sent = { request, requested_at: now(), due_at: null, check_at: null } as const;
  await act(async () => {
    await db.outbox.clear();
    await receive("delivery", { ...delivery, ...sent, state: "submitting" }, row);
  });
  await screen.findByText("Going out now");
  expect(document.activeElement).toBe(heading);
});

test("only the button publishes a scheduled post now, and not Enter on the choice", async () => {
  await openKept(OLD_TIME, MASTODON);
  await openTimeForm();
  await userEvent.click(radio("Now"));
  expect(document.activeElement).toBe(radio("Now"));
  await userEvent.keyboard("{Enter}");
  await inOrder(async () => {});
  expect(await db.outbox.count()).toBe(0);

  await userEvent.click(radio("Another time"));
  await userEvent.clear(time());
  // This only saves, so it works as in any other form.
  await userEvent.type(time(), `${TIMES[1]}{Enter}`);
  await screen.findByText(`Being moved to ${formatTime(NEW_TIME)}`);

  await openTimeForm();
  await userEvent.click(radio("Now"));
  (await button("Publish now on Mastodon")).focus();
  await userEvent.keyboard("{Enter}");
  await screen.findByText("Waiting to be sent");
});

test("nobody has chosen to publish now because the old time has just passed", async () => {
  await openKept(now() - 5, MASTODON);
  await openTimeForm();
  expect(radio("Now").checked).toBe(false);
  expect(radio("Another time").checked).toBe(true);
  await userEvent.clear(time());
  await userEvent.type(time(), TIMES[1]);
  await userEvent.click(await button("Save"));
  await screen.findByText(`Being moved to ${formatTime(NEW_TIME)}`);
});

test("says offline what becomes of a scheduled post that should go out now", async () => {
  fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
  await openKept(OLD_TIME, MASTODON);
  await openTimeForm();
  expect(screen.queryByText(/^You are offline, so/)).toBeNull();
  await userEvent.click(radio("Now"));
  await screen.findByText(
    "You are offline, so Piggy publishes this when it can be reached. Until then, the old time counts. If it takes more than 15 minutes, Piggy asks you again, and does not publish at the old time any more.",
  );
  await userEvent.click(await button("Publish now on Mastodon"));
  await screen.findByText(`${oldTimeHint(`, ${formatTime(OLD_TIME)}`)} ${IF_LATE}`);
  expect(await db.outbox.count()).toBe(1);
});

test("a post that the server never heard of can go out now instead of later", async () => {
  fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
  const { id, channels } = await open("Hello", MASTODON);
  const [channel = ""] = channels;
  const deliveries = [{ channel, reminder: false, ...content("Hello") }];
  await act(() => publish(db, id, { at: OLD_TIME, deliveries }));
  await openTimeForm();
  await userEvent.click(radio("Now"));
  // Piggy cannot publish it at the old time either.
  await screen.findByText(/when it can be reached. If it takes more than 15 minutes, Piggy asks/);
  await userEvent.click(await button("Publish now on Mastodon"));
  await screen.findByText("Waiting to be sent");
  expect(await published()).toMatchObject([{ at: null, deliveries }]);
});

test("nothing changes without another time", async () => {
  await openKept(OLD_TIME, MASTODON);
  const leave = [
    () => userEvent.click(screen.getByRole("button", { name: "Cancel" })),
    () => userEvent.keyboard("{Escape}"),
  ];
  for (const close of leave) {
    await openTimeForm();
    const time = screen.getByLabelText("Date and time");
    await userEvent.clear(time);
    await userEvent.type(time, TIMES[1]);
    await close();
    expect(timeForm()).toBeNull();
    expect(document.activeElement).toBe(await button("Change time"));
  }
  await openTimeForm();
  await userEvent.click(await button("Save"));
  await vi.waitFor(() => expect(timeForm()).toBeNull());
  expect(await db.outbox.count()).toBe(0);
  screen.getByText(`Scheduled for ${formatTime(OLD_TIME)}`);
});

test("a post can move to the next free time, which is not the one that it has", async () => {
  await atEight();
  await openKept(nineIn(0), MASTODON);
  await openTimeForm();
  await shows(nineIn(1));
  const other = screen.getByRole("radio", { name: "Another time" });
  await vi.waitFor(() => expect(document.activeElement).toBe(other));
  await userEvent.click(await next());
  expect(screen.queryByLabelText("Date and time")).toBeNull();
  await act(() => receive("delivery", deliveryLike({ due_at: nineIn(1) })));
  await shows(nineIn(2));
  await userEvent.click(await button("Save"));
  await screen.findByText(`The next free time is now ${formatTime(nineIn(2))}.`, { exact: false });
  expect(await db.outbox.count()).toBe(0);
  const save = await button("Save");
  fireEvent.click(save, { detail: 2 });
  expect(await db.outbox.count()).toBe(0);
  await userEvent.click(save);
  await screen.findByText(`Being moved to ${formatTime(nineIn(2))}`);
});

test("the others get the old time of a post that moves, and not the new one", async () => {
  await atEight();
  // The old time has passed, and nobody knows here whether the post is out.
  const passed = deliveryLike({ state: "pending", due_at: now() - 60 });
  const ahead = deliveryLike({ state: "pending", due_at: nineIn(0) });
  await receive("delivery", passed);
  await receive("delivery", ahead);
  expect(await loadNextFree(db, newId())).toBe(nineIn(1));
  await reschedule(db, ahead.post, [ahead], nineIn(1));
  expect(await loadNextFree(db, newId())).toBe(nineIn(0));
  await reschedule(db, passed.post, [passed], nineIn(0));
  expect(await loadNextFree(db, newId())).toBe(nineIn(2));
});

test("only a post that Piggy has completely can move", async () => {
  const { delivery, row } = await openKept(OLD_TIME, MASTODON, BLUESKY);
  await button("Change time");
  await act(async () => {
    const x = await receive("channel", X);
    const due = { post: delivery.post, due_at: OLD_TIME };
    await receive("delivery", deliveryLike({ ...due, channel: x }));
  });
  await screen.findByText("Buffer has this post, so you have to unschedule it to change its time.");
  await button("Unschedule to edit");
  expect(screen.queryByRole("button", { name: "Change time" })).toBeNull();
  await act(() => receive("delivery", { ...delivery, state: "unknown" }, row));
  await screen.findByText(/^Piggy does not know if it is scheduled/);
  expect(screen.queryByRole("button", { name: "Change time" })).toBeNull();
});

test.each<{ what: string; news: Partial<Delivery> }>([
  { what: "the post goes out", news: { state: "submitting" } },
  { what: "another device replaces the post", news: { request: newId(), content: content("No") } },
])("$what while the user chooses another time, so that is over", async ({ news }) => {
  const { delivery, row } = await openKept(OLD_TIME, MASTODON);
  await openTimeForm();
  await userEvent.clear(screen.getByLabelText("Date and time"));
  await userEvent.type(screen.getByLabelText("Date and time"), TIMES[1]);
  await act(() => receive("delivery", { ...delivery, ...news }, row));
  await screen.findByText(/^The time was not changed. The post is going out, or it was changed/);
  expect(timeForm()).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "Where it is" }));
  expect(await db.outbox.count()).toBe(0);
});

test("a new time that is being stored cannot be canceled any more", async () => {
  await openKept(OLD_TIME, MASTODON);
  await openTimeForm();
  await userEvent.clear(screen.getByLabelText("Date and time"));
  await userEvent.type(screen.getByLabelText("Date and time"), TIMES[1]);
  let goOn = () => {};
  inOrder(() => new Promise<void>((resolve) => (goOn = resolve)));
  await userEvent.click(await button("Save"));
  await userEvent.keyboard("{Escape}");
  await userEvent.click(await button("Cancel"));
  expect(timeForm()).not.toBeNull();
  await act(async () => goOn());
  await screen.findByText(`Being moved to ${formatTime(NEW_TIME)}`);
  expect(timeForm()).toBeNull();
  expect(screen.queryByText(/^The time was not changed/)).toBeNull();
});

/** There can be many deliveries, so they take longer to read than the outbox. */
function readDeliveriesSlowly() {
  const collection = Object.getPrototypeOf(db.rows.toCollection());
  const { toArray } = collection;
  vi.spyOn(collection, "toArray").mockImplementation(async function (this: unknown, ...args) {
    const rows = await toArray.apply(this, args);
    if (!Dexie.currentTransaction && rows?.[0]?.entity === "delivery") {
      await new Promise((resolve) => setTimeout(resolve, 150));
    }
    return rows;
  });
}

test("an answer of the server does not end the choice of another time", async () => {
  readDeliveriesSlowly();
  const { delivery, row } = await openKept(OLD_TIME, MASTODON);
  await act(() => reschedule(db, delivery.post, [delivery], OLD_TIME + 3600));
  await screen.findByText(/^Being moved to/);
  await openTimeForm();
  const time = screen.getByLabelText<HTMLInputElement>("Date and time");
  await userEvent.clear(time);
  await userEvent.type(time, TIMES[1]);
  const [moved] = await db.outbox.toArray();
  const request = moved?.change.id ?? "";
  const data = { ...delivery, request, due_at: OLD_TIME + 3600 };
  const rows: WireRow[] = [{ entity: "delivery", id: row, seq: Date.now() + 1, data }];
  await act(() => finishPush(db, { results: [{ id: request, error: null }], rows }));
  await screen.findByText(`Scheduled for ${formatTime(OLD_TIME + 3600)}`);
  expect(screen.queryByText(/^The time was not changed/)).toBeNull();
  // It is the same field, with what the user typed.
  expect(screen.getByLabelText("Date and time")).toBe(time);
  expect(time.value).toBe(TIMES[1]);
});

test("the first answer of the server does not end the choice of another time either", async () => {
  readDeliveriesSlowly();
  const { id, channels } = await open("Hello", MASTODON);
  const [channel = ""] = channels;
  const deliveries = [{ channel, reminder: false, ...content("Hello") }];
  await act(async () => {
    await sendAll();
    await publish(db, id, { at: OLD_TIME, deliveries });
  });
  await openTimeForm();
  const time = screen.getByLabelText<HTMLInputElement>("Date and time");
  await userEvent.clear(time);
  await userEvent.type(time, TIMES[1]);
  const request = (await db.outbox.toArray()).at(-1)?.change.id ?? "";
  const kept = { post: id, channel, request, due_at: OLD_TIME, content: content("Hello") };
  const data = deliveryLike({ ...kept, state: "pending" });
  const rows: WireRow[] = [{ entity: "delivery", id: newId(), seq: Date.now() + 1, data }];
  await act(() => finishPush(db, { results: [{ id: request, error: null }], rows }));
  await screen.findByText(`Scheduled for ${formatTime(OLD_TIME)}`);
  expect(screen.getByLabelText("Date and time")).toBe(time);
  expect(time.value).toBe(TIMES[1]);
});

const oldTimeHint = (time: string) =>
  `The new time is not confirmed yet. If Piggy does not have it, the post goes out at the old one${time}.`;
const IF_LATE =
  "If Piggy gets the new one more than 15 minutes late, it does not publish the post, and asks you again.";

test("says offline what becomes of a post whose new time the server does not know", async () => {
  fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
  const { delivery } = await openKept(OLD_TIME, MASTODON);
  await act(() => reschedule(db, delivery.post, [delivery], NEW_TIME));
  const old = oldTimeHint(`, ${formatTime(OLD_TIME)}`);
  await screen.findByText(old);
  const lastRequest = async () => ({
    ...delivery,
    request: (await db.outbox.toArray()).at(-1)?.change.id ?? "",
  });
  const earlier = await lastRequest();
  await act(() => reschedule(db, delivery.post, [earlier], OLD_TIME - 3600));
  await screen.findByText(`${old} ${IF_LATE}`);
  // The answer to that one got lost, so nobody here knows which time Piggy has.
  const lost = await lastRequest();
  await act(async () => {
    await db.outbox.toCollection().modify({ sent: true });
    await reschedule(db, delivery.post, [lost], NEW_TIME);
  });
  await screen.findByText(`${oldTimeHint("")} ${IF_LATE}`);
  // The list shows the new time too.
  const nav = within(screen.getByRole("navigation"));
  await userEvent.click(nav.getByRole("link", { name: /^Scheduled/ }));
  const scheduled = await screen.findByRole("region", { name: "Scheduled" });
  await within(scheduled).findByText(/Being moved to /);
});

test("names no old time offline if the accounts had different ones", async () => {
  fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
  const { delivery } = await openKept(OLD_TIME, MASTODON);
  const bluesky = await act(() => receive("channel", BLUESKY));
  const other = deliveryLike({
    ...{ post: delivery.post, channel: bluesky, state: "pending", content: content("Hello") },
    due_at: OLD_TIME + 3600,
  });
  await act(() => receive("delivery", other));
  await act(() => reschedule(db, delivery.post, [delivery, other], NEW_TIME));
  await screen.findByText(`${oldTimeHint("")} ${IF_LATE}`);
});

test("says clearly when the service only sends a reminder", async () => {
  const tiktok = channelLike({ platform: "tiktok", reminders: "choice", default_reminder: true });
  await open("Hello", tiktok);
  await screen.findByText(/Nobody sees this until you publish it yourself/);
  await button("Send the reminder now");
  await userEvent.click(await tab(/^TikTok/));
  await userEvent.click(screen.getByRole("radio", { name: "Buffer publishes it" }));
  await button("Publish now on TikTok");
});

test("a channel that failed can be tried again while others are scheduled", async () => {
  const due_at = now() + 7200;
  const { id, channels } = await open("Hello", X, LINKEDIN);
  const [x = "", linkedin = ""] = channels;
  const [shared = segment("")] = (await storedPost(id))?.segments ?? [];
  await act(async () => {
    const segments = [{ id: shared.id, text: "Hello", media: [] }];
    const common = { post: id, due_at, content: { segments, settings: {} } };
    await receive("delivery", deliveryLike({ ...common, channel: x }));
    await receive(
      "delivery",
      deliveryLike({ ...common, channel: linkedin, state: "failed", error: "LinkedIn said no." }),
    );
  });
  await screen.findByText("LinkedIn said no.");
  await userEvent.click(await button("Schedule it again"));
  await vi.waitFor(() => expect(screen.queryByText("LinkedIn said no.")).toBeNull());
  expect(await published()).toMatchObject([{ at: due_at, deliveries: [{ channel: linkedin }] }]);
});

test("a channel that is tried again keeps its place in the list", async () => {
  const byHand = channelLike({ service: "direct", platform: "x", reminders: "always" });
  const { id, channels } = await open("Hello", MASTODON, BLUESKY, byHand);
  const [shared = segment("")] = (await storedPost(id))?.segments ?? [];
  const segments = [{ id: shared.id, text: "Hello", media: [] }];
  await act(async () => {
    for (const [index, state] of (["published", "failed", "unknown"] as const).entries()) {
      const delivery = { post: id, channel: channels[index], content: { segments, settings: {} } };
      await receive("delivery", deliveryLike({ ...delivery, state }));
    }
  });
  await userEvent.click(await button("Publish it now"));
  await screen.findByText("Waiting to be sent");
  const fates = [...document.querySelectorAll(".fate")].map(({ textContent }) => textContent);
  expect(fates).toEqual([
    expect.stringMatching(/Mastodon.*Published$/),
    expect.stringMatching(/Bluesky.*Waiting to be sent$/),
    expect.stringMatching(/X.*by hand/),
  ]);
});

test.each([
  { what: "moved since", failed: OLD_TIME, others: [OLD_TIME, OLD_TIME], at: NEW_TIME },
  { what: "moved after that time", failed: 1_000, others: [OLD_TIME, OLD_TIME], at: NEW_TIME },
  { what: "other times", failed: OLD_TIME, others: [NEW_TIME, NEW_TIME + 60], at: OLD_TIME },
])("a channel is tried again at the time that the page shows: $what", async (times) => {
  const { id, channels } = await open("Hello", MASTODON, BLUESKY, TELEGRAM);
  const [shared = segment("")] = (await storedPost(id))?.segments ?? [];
  const segments = [{ id: shared.id, text: "Hello", media: [] }];
  const due = [times.failed, ...times.others];
  const common = { post: id, content: { segments, settings: {} } };
  const deliveries = channels.map((channel, index) =>
    deliveryLike({
      ...{ ...common, channel, due_at: due[index] ?? null },
      state: index === 0 ? "failed" : "pending",
    }),
  );
  await act(async () => {
    for (const delivery of deliveries) {
      await receive("delivery", delivery);
    }
    if (times.at === NEW_TIME) {
      await reschedule(db, id, deliveries.slice(1), NEW_TIME);
    }
  });
  await userEvent.click(await button("Schedule it again"));
  await vi.waitFor(async () =>
    expect(await published()).toMatchObject([
      { at: times.at, deliveries: [{ channel: channels[0] }] },
    ]),
  );
});

test("an old text is not offered again, because the server would refuse it", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  const common = { post: id, due_at: now() + 7200, content: content("Before") };
  await act(async () => {
    await receive("delivery", deliveryLike({ ...common, channel: channels[0] }));
    await receive("delivery", deliveryLike({ ...common, channel: channels[1], state: "failed" }));
  });
  await screen.findByText(/^The post was changed since then. To publish it on LinkedIn/);
  expect(screen.queryByRole("button", { name: "Schedule it again" })).toBeNull();
});

test("a failed channel can be left out", async () => {
  const { id, channels } = await open("Hello", X);
  await act(() =>
    receive("delivery", deliveryLike({ post: id, channel: channels[0], state: "failed" })),
  );
  await userEvent.click(await button("Leave out X"));
  await vi.waitFor(() => expect(screen.queryByText("Not published")).toBeNull());
  expect((await storedPost(id))?.channels).toEqual([]);
});

test("the user says what became of a post when nobody else knows", async () => {
  const { id, channels } = await open("Hello", X);
  const unknown = deliveryLike({ post: id, channel: channels[0], state: "unknown" });
  await act(() => receive("delivery", { ...unknown, content: content("Hello") }));
  await screen.findByText(
    /^Is it on X \(Acme\)\? If it still waits in Buffer, do nothing here yet/,
  );
  await button("It is in neither place");
  expect(screen.queryByRole("button", { name: /^Publish/ })).toBeNull();
  await userEvent.click(await button("It was published"));
  await screen.findByText("Your answer is on its way to the server.");
});

test("asks the user only what they can know", async () => {
  const { id, channels } = await open("Hello", X);
  const unknown = deliveryLike({ post: id, channel: channels[0], state: "unknown" });
  const row = await act(() => receive("delivery", { ...unknown, check_at: now() + 30 }));
  await screen.findByText(/^Piggy looks in Buffer within a minute/);
  expect(screen.queryByRole("button", { name: /there$/ })).toBeNull();

  // It did not find out, and the post is not due.
  await act(() => receive("delivery", { ...unknown, due_at: now() + 7200 }, row));
  await screen.findByText(/^Is it in Buffer\?/);
  await screen.findByText("Piggy does not know if it is scheduled");
  await button("It is not there");
  expect(screen.queryByRole("button", { name: "It was published" })).toBeNull();
});

test("a post that Piggy publishes itself is with Piggy or on the platform", async () => {
  const { id, channels } = await open("Hello", MASTODON);
  const known = deliveryLike({ post: id, channel: channels[0], state: "pending" });
  const later = { due_at: now() + 7200, check_at: now() + 7200 };
  const row = await act(() => receive("delivery", { ...known, ...later }));
  await screen.findByText(/^Scheduled for/);
  await button("Unschedule to edit");

  const unknown = { ...known, state: "unknown" } as const;
  await act(() => receive("delivery", { ...unknown, check_at: now() + 30 }, row));
  await screen.findByText(/^Piggy looks on Mastodon within a minute/);
  await act(() => receive("delivery", unknown, row));
  await screen.findByText(
    "Is it on Mastodon (Bakery)? Piggy does not publish it again before it knows.",
  );
  await button("It was published");
  await button("It is not there");
});

test("the user looks for a post where Piggy cannot, and gets a link for that", async () => {
  const { id, channels } = await open("Hello", TELEGRAM);
  const [channel = ""] = channels;
  const unknown = deliveryLike({ post: id, channel, state: "unknown" });
  await act(() => receive("delivery", unknown));
  await screen.findByText(/^Is it on Telegram \(Acme News\)\?/);
  const link = () => screen.queryByRole("link", { name: "Open Acme News on Telegram" });
  expect(link()?.getAttribute("href")).toBe("https://t.me/acmenews");
  await button("It was published");
  await button("It is not there");
  expect(screen.queryByRole("button", { name: "Ask again" })).toBeNull();

  // Only a post leads to a private chat, and not one from the time when it was public.
  const out = { channel, state: "published" } as const;
  const old = { ...out, published_at: 3, url: "https://t.me/acmenews/1" };
  await act(() => receive("delivery", deliveryLike(old)));
  await act(() => receive("channel", { ...TELEGRAM, handle: null }, channel));
  await vi.waitFor(() => expect(link()).toBeNull());
  const [first, last] = ["https://t.me/c/1/1", "https://t.me/c/1/2"];
  await act(() => receive("delivery", deliveryLike({ ...out, published_at: 2, url: last })));
  await act(() => receive("delivery", deliveryLike({ ...out, published_at: 1, url: first })));
  await vi.waitFor(() => expect(link()?.getAttribute("href")).toBe(last));
});

test("Piggy has to be running when it publishes a post itself", async () => {
  await open("Hello", X, MASTODON);
  expect(screen.queryByText(/has to be running/)).toBeNull();
  await userEvent.click(await screen.findByRole("radio", { name: "Later" }));
  await screen.findByText(
    "Piggy publishes to Mastodon (Bakery) by itself, so it has to be running at that time.",
  );
  await userEvent.click(screen.getByRole("checkbox", { name: "Mastodon Bakery" }));
  await vi.waitFor(() => expect(screen.queryByText(/has to be running/)).toBeNull());
});

test("says offline how late a post can still go out", async () => {
  fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
  await open("Hello", X, MASTODON);
  const hint = async () =>
    (await screen.findByText(/^You are offline, so Piggy publishes/)).textContent;
  expect(await hint()).toMatch(/If that is more than 15 minutes from now, it asks you again\.$/);
  await userEvent.click(screen.getByRole("radio", { name: "Later" }));
  expect(await hint()).toMatch(
    /If that is after the time you chose, it asks you again\. Only on Mastodon \(Bakery\), it still goes out up to 15 minutes late\.$/,
  );
  await userEvent.click(screen.getByRole("checkbox", { name: "X Acme" }));
  await expect
    .poll(hint)
    .toMatch(/If that is more than 15 minutes after the time you chose, it asks you again\.$/);
  await userEvent.click(screen.getByRole("checkbox", { name: "X Acme" }));
  await userEvent.click(screen.getByRole("checkbox", { name: "Mastodon Bakery" }));
  await expect.poll(hint).toMatch(/If that is after the time you chose, it asks you again\.$/);
});

test("says which one of two Mastodon accounts can go out late", async () => {
  fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
  await open("Hello", MASTODON, { ...MASTODON, service: "postiz", name: "Cafe" });
  await userEvent.click(await screen.findByRole("radio", { name: "Later" }));
  await screen.findByText(/^Piggy publishes to Mastodon \(Bakery\) by itself, so/);
  await screen.findByText(
    /Only on Mastodon \(Bakery\), it still goes out up to 15 minutes late\.$/,
  );
});

test("says when Piggy tries again to publish, and still takes the post back", async () => {
  const { id, channels } = await open("Hello", MASTODON);
  const error = "Mastodon cannot be reached at the moment. Piggy tries again.";
  const requested_at = now();
  const pending = {
    post: id,
    channel: channels[0],
    state: "pending",
    requested_at,
    error,
  } as const;
  const row = await act(() =>
    receive("delivery", deliveryLike({ ...pending, check_at: now() + 60 })),
  );
  await screen.findByText(/^Not published yet, next try /);
  screen.getByText(error);
  await button("Unschedule to edit");
  // Trying again does not help if the account was removed.
  await act(() => receive("channel", { ...MASTODON, state: "gone" }, channels[0]));
  await screen.findByText(/Otherwise this does not go out/);
  expect(screen.queryByText(error)).toBeNull();
  await act(() => receive("channel", MASTODON, channels[0]));
  // Now it goes through.
  await act(() => receive("delivery", deliveryLike({ ...pending, error: null }), row));
  await screen.findByText("Going out now");
});

test("does not pretend that Piggy publishes a post that is long due", async () => {
  const { id, channels } = await open("Hello", MASTODON);
  const [channel = ""] = channels;
  const missed = { post: id, channel, state: "pending", requested_at: now() - 7200 } as const;
  const due_at = now() - 14 * 60;
  const row = await act(() => receive("delivery", deliveryLike({ ...missed, due_at })));
  await screen.findByText("Going out now", { selector: ".status.busy" });
  for (const late of [
    { due_at: now() - 16 * 60 },
    { due_at: null },
    { due_at: null, state: "submitting" } as const,
  ]) {
    await act(() => receive("delivery", deliveryLike({ ...missed, due_at }), row));
    await screen.findByText("Going out now");
    await act(() => receive("delivery", deliveryLike({ ...missed, ...late }), row));
    await screen.findByText(/^Should have gone out /, { selector: ".status.bad" });
  }
  // The others publish on their own.
  await act(() => receive("channel", { ...MASTODON, service: "buffer" }, channel));
  await screen.findByText("Going out now", { selector: ".status.busy" });
});

test("says that a post does not go out if its account does not work", async () => {
  const { id, channels } = await open("Hello", MASTODON);
  const [channel = ""] = channels;
  const due_at = now() + 7200;
  const waiting = { post: id, channel, state: "pending", due_at, check_at: due_at } as const;
  await act(() => receive("delivery", deliveryLike(waiting)));
  await screen.findByText(/^Scheduled for/);
  expect(screen.queryByText(/does not go out/)).toBeNull();

  const note = "Mastodon does not accept the access token any more. Replace it in the settings.";
  await act(() => receive("channel", { ...MASTODON, state: "reconnect", note }, channel));
  await screen.findByText(`${note} Otherwise this does not go out.`);
  await act(() => receive("channel", { ...MASTODON, state: "gone" }, channel));
  const gone =
    "This account is not connected any more. Add it again in the settings. Otherwise this does not go out.";
  await screen.findByText(gone);
  await userEvent.click(await screen.findByRole("link", { name: /^Scheduled.*1/ }));
  const list = await screen.findByRole("region", { name: "Needs attention" });
  within(list).getByText(gone);
  // The user takes it back.
  await act(async () => {
    const [row] = (await rowsOf(db, "delivery").toArray()) as Row<"delivery">[];
    await receive("delivery", deliveryLike({ ...waiting, canceling: true }), row?.id);
  });
  await screen.findByRole("region", { name: "Scheduled" });
  screen.getByRole("link", { name: "Scheduled" });
});

test("the second click of a double click on a link does nothing on the page that it opens", async () => {
  await receive("channel", MASTODON);
  history.replaceState(null, "", "/drafts");
  render(<App />);
  fireEvent.click(await button("New draft"), { detail: 1 });
  const channel = await screen.findByRole<HTMLInputElement>("checkbox", { name: /^Mastodon/ });
  const add = await button("Add to thread");
  const fields = () => screen.getAllByRole("textbox", { name: /^Text/ });
  for (const detail of [2, 3]) {
    // A list of the browser opens before the click.
    expect(fireEvent.mouseDown(channel, { detail })).toBe(false);
    expect(fireEvent.click(channel, { detail })).toBe(false);
    fireEvent.click(add, { detail });
  }
  expect(channel.checked).toBe(false);
  expect(fields()).toHaveLength(1);
  // From the keyboard, and then a double click that stays on the page.
  for (const detail of [0, 1, 2]) {
    expect(fireEvent.mouseDown(add, { detail })).toBe(true);
    fireEvent.click(add, { detail });
  }
  expect(fields()).toHaveLength(4);
});

test("the menu says how many posts need attention", async () => {
  const { id, channels } = await open("Hello", MASTODON);
  const [channel = ""] = channels;
  await act(() => receive("delivery", deliveryLike({ post: id, channel, state: "failed" })));
  await screen.findByRole("link", { name: /^Scheduled\s*1\s*needs your attention$/ });
  const other = newId();
  await savePost(db, other, [], [{ id: newId(), text: "Hi", media_ids: [] }]);
  await addChannel(db, other, channel, {});
  await act(() => receive("delivery", deliveryLike({ post: other, channel, state: "failed" })));
  await screen.findByRole("link", { name: /^Scheduled\s*2\s*need your attention$/ });
});

test("only the account that does not work keeps a post back", async () => {
  const cafe = { ...MASTODON, name: "Cafe", state: "gone" } as const;
  const { id, channels } = await open("Hello", MASTODON, cafe);
  const due_at = now() + 7200;
  for (const channel of channels) {
    const waiting = { post: id, channel, state: "pending", due_at, check_at: due_at } as const;
    await act(() => receive("delivery", deliveryLike(waiting)));
  }
  await userEvent.click(await screen.findByRole("link", { name: /^Scheduled.*1/ }));
  const list = await screen.findByRole("region", { name: "Needs attention" });
  const [bakery, other] = within(list)
    .getAllByText(/: Scheduled for/)
    .map((status) => status.closest("li")?.textContent)
    .sort();
  expect(bakery).toMatch(/^Mastodon \(Bakery\)/);
  expect(bakery).not.toContain("does not go out");
  expect(other).toMatch(/^Mastodon \(Cafe\).*does not go out/);
});

test("what Piggy did not publish stays red next to what a service is late with", async () => {
  const { id, channels } = await open("Hello", X, MASTODON);
  const due_at = now() - 7200;
  for (const [index, state] of (["scheduled", "pending"] as const).entries()) {
    const late = deliveryLike({ post: id, channel: channels[index], state, due_at });
    await act(() => receive("delivery", late));
  }
  await userEvent.click(await screen.findByRole("link", { name: "Scheduled" }));
  await screen.findByText(/^X \(Acme\): Should have gone out/, { selector: ".status.busy" });
  screen.getByText(/^Mastodon \(Bakery\): Should have gone out/, { selector: ".status.bad" });
});

test("a thread that stopped in the middle is only published in part", async () => {
  const { id, channels } = await open("Hello", MASTODON);
  const segments = [...content("One").segments, ...content("Two").segments];
  const out = { state: "published", content: { segments, settings: {} } } as const;
  const thread = deliveryLike({ post: id, channel: channels[0], ...out, parts: ["1", "2"] });
  const row = await act(() => receive("delivery", thread));
  await screen.findByText("Published", { selector: ".status.good" });
  await act(() => receive("delivery", { ...thread, parts: ["1"], error: "It stopped." }, row));
  await screen.findByText("Published in part", { selector: ".status.bad" });
  screen.getByText("It stopped.");
});

test("the user decides about the rest of a thread that stopped", async () => {
  const { id, channels } = await open("One", MASTODON);
  const [channel = ""] = channels;
  const image = await receive("media", storedImage("A pig"));
  const thread = {
    segments: [
      { id: newId(), text: "One", media: [] },
      { id: newId(), text: "Two", media: [{ id: image, alt_text: "A pig" }] },
      { id: newId(), text: "Three", media: [] },
    ],
    settings: { spoiler_text: "Mud" },
  };
  const out = { post: id, channel, state: "published", published_at: now() } as const;
  const stopped = deliveryLike({ ...out, content: thread, parts: ["1"], error: "It stopped." });
  // Piggy still looks for the next post.
  const row = await act(() => receive("delivery", { ...stopped, check_at: now() + 30 }));
  await screen.findByText(/^Published in part/);
  expect(screen.queryByRole("button", { name: /new draft$/ })).toBeNull();
  const nav = within(screen.getByRole("navigation"));
  nav.getByRole("link", { name: "Scheduled" });

  await act(() => receive("delivery", stopped, row));
  await userEvent.click(await nav.findByRole("link", { name: /^Scheduled.*1/ }));
  const list = await screen.findByRole("region", { name: "Needs attention" });
  await userEvent.click(within(list).getByRole("link", { name: "One" }));

  await userEvent.click(await button("Leave it like this"));
  await nav.findByRole("link", { name: "Scheduled" });
  const leave = () => screen.queryByRole("button", { name: "Leave it like this" });
  await vi.waitFor(() => expect(leave()).toBeNull());
  expect(document.activeElement?.textContent).toContain("Published in part");

  // On some networks, nobody knows whether the next one is there.
  screen.getByText(/Look on Mastodon first\./);
  await sendAll();
  await userEvent.click(await button("Copy missing posts to a new draft"));
  await screen.findByRole("heading", { level: 1, name: "Draft" });
  const texts = await screen.findAllByRole<HTMLTextAreaElement>("textbox", { name: /^Text/ });
  expect(texts.map(({ value }) => value)).toEqual(["Two", "Three"]);
  await tab(/^Mastodon/);
  const copy = await storedPost(location.pathname.split("/").at(-1) ?? "");
  expect(copy).toMatchObject({
    segments: [{ media_ids: [image] }, { media_ids: [] }],
    channels: [channel],
    variants: { [channel]: { settings: { spoiler_text: "Mud" } } },
  });
  // They were done with the thread before. Another device can have deleted it since.
  expect((await db.outbox.toArray()).map(({ row }) => row)).not.toContain(id);
});

const ARTICLES = channelLike({ service: "direct", platform: "devto", name: "Acme" });
const idOnPage = () => location.pathname.split("/").at(-1) ?? "";

/** Presses "Duplicate" and waits for the page of the copy. */
async function duplicate(id: string) {
  await userEvent.click(await button("Duplicate"));
  await vi.waitFor(() => expect(idOnPage()).not.toBe(id));
  await screen.findByText("Copied to a new draft.");
  return idOnPage();
}

test("a copy of a published post is a draft for the same channels", async () => {
  const { id, channels } = await open("Hello", ARTICLES, X);
  const [devto = "", x = ""] = channels;
  const settings = { title: "Mud", ai_disclosure_level: "no_ai" };
  await saveSettings(db, id, devto, { settings });
  await saveVariant(db, id, x, null, [segment("Hello X")]);
  const out = { post: id, state: "published", published_at: now() } as const;
  for (const channel of channels) {
    await receive("delivery", deliveryLike({ ...out, channel, content: content("Hello") }));
  }
  // The page still shows a channel as chosen that was taken out while the post went out.
  await removeChannel(db, id, x);
  await sendAll();
  await screen.findByRole("heading", { level: 1, name: "Published post" });
  const before = await storedPost(id);

  const copy = await duplicate(id);
  const heading = await screen.findByRole("heading", { level: 1, name: "Draft" });
  await vi.waitFor(() => expect(document.activeElement).toBe(heading));
  expect(screen.getByRole("textbox", { name: "Text" })).toHaveProperty("value", "Hello");
  for (const name of [/^Dev.to/, /^X/]) {
    expect(screen.getByRole("checkbox", { name })).toHaveProperty("checked", true);
  }
  expect(await storedPost(copy)).toMatchObject({
    channels: [devto, x],
    variants: {
      [devto]: { segments: null, settings: { title: "Mud" } },
      [x]: { segments: [{ text: "Hello X" }] },
    },
  });
  // The user has to say this about the copy too.
  await screen.findByText(/Set the part that AI wrote\./);
  expect(await storedPost(id)).toEqual(before);
  expect((await db.outbox.toArray()).map(({ row }) => row)).not.toContain(id);
});

test("a scheduled post can be copied, but not deleted", async () => {
  const { id, channels } = await open("Hello", X);
  const [channel] = channels;
  const due_at = now() + 3600;
  await act(() =>
    receive("delivery", deliveryLike({ post: id, channel, due_at, content: content("Hello") })),
  );
  await screen.findByRole("heading", { level: 1, name: "Scheduled post" });
  expect(screen.queryByRole("button", { name: "Delete" })).toBeNull();
  await duplicate(id);
  // The second click of a double click can arrive at "Delete" on the page of the copy.
  fireEvent.click(await button("Delete"), { detail: 2 });
  // It is not on its way, so it can be changed, published at another time and deleted.
  await userEvent.type(await screen.findByRole("textbox", { name: "Text" }), " again");
  await button("Publish now on X");
  await button("Delete");
  await vi.waitFor(async () =>
    expect((await storedPost(idOnPage()))?.segments).toMatchObject([{ text: "Hello again" }]),
  );
  expect((await storedPost(id))?.segments).toMatchObject([{ text: "Hello" }]);
});

test("a copy has the last words that were typed, and comes once", async () => {
  const { id } = await open("Hello", X);
  let release = () => {};
  // Like a device that is slow.
  inOrder(() => new Promise<void>((resolve) => (release = resolve)));
  onTestFinished(() => release());
  fireEvent.change(textbox(), { target: { value: "Hello world" } });
  const press = await button("Duplicate");
  fireEvent.click(press);
  fireEvent.click(press);
  release();
  await vi.waitFor(() => expect(idOnPage()).not.toBe(id));
  // The second click of a slow double click gets to the page of the copy.
  await screen.findByRole("heading", { level: 1, name: "Draft" });
  fireEvent.click(await button("Duplicate"), { detail: 2 });
  await inOrder(async () => {});
  expect(await rowsOf(db, "post").count()).toBe(2);
  expect((await storedPost(idOnPage()))?.segments).toMatchObject([{ text: "Hello world" }]);
});

test("a copy of what an agent wrote has to be read too", async () => {
  const { id, channels } = await open("Hello", X);
  const [x = ""] = channels;
  const own = { segments: [segment("Hello X")], settings: {}, reminder: null };
  const post = { ...NO_POST, segments: [segment("Hello")], channels, variants: { [x]: own } };
  await act(() => receive("post", { ...post, origin: "Claude" }, id));
  await screen.findByText(/worked on this draft/);
  await duplicate(id);
  await screen.findByText(/worked on this draft/);
  await userEvent.click(await button("Publish now on X"));
  await screen.findByText(/You have not looked at this version yet/);
  expect(await published()).toEqual([]);
});

test("nothing is copied, and the page stays, while it shows something that could not be stored", async () => {
  const { id } = await open("Hello", X);
  const put = vi.spyOn(db.rows, "put").mockRejectedValueOnce(new Error("Quota exceeded"));
  await userEvent.type(textbox(), "!");
  await screen.findByText(/^Your last change is not saved/);
  put.mockRestore();
  await userEvent.click(await button("Duplicate"));
  await screen.findByText(/^The post was not duplicated\..*could not store your last change/);
  expect(idOnPage()).toBe(id);
  expect(textbox().value).toBe("Hello!");
  expect(await rowsOf(db, "post").count()).toBe(1);
});

test("a button that goes away leaves the focus at the post, and its new state is read out", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN, PINTEREST);
  const [x, linkedin, pinterest] = channels;
  const [shared = segment("")] = (await storedPost(id))?.segments ?? [];
  const content = { segments: [{ id: shared.id, text: "Hello", media: [] }], settings: {} };
  const row = await act(async () => {
    const failed = { post: id, state: "failed", content } as const;
    await receive("delivery", deliveryLike({ ...failed, channel: linkedin }));
    await receive("delivery", deliveryLike({ ...failed, channel: pinterest }));
    return receive("delivery", deliveryLike({ ...failed, channel: x, state: "unknown" }));
  });
  const where = () => within(screen.getByRole("region", { name: "Where it is" }));
  await button("It is in neither place");
  await screen.findAllByRole("button", { name: "Publish it now" });
  const linkedIn = where().getByText("LinkedIn").closest("li") as HTMLElement;
  await userEvent.click(within(linkedIn).getByRole("button", { name: "Publish it now" }));
  await within(linkedIn).findByText("Waiting to be sent");
  expect(document.activeElement).toBe(linkedIn);

  await userEvent.click(await button("Leave out Pinterest"));
  expect(document.activeElement?.tagName).toBe("H1");
  await vi.waitFor(() => expect(where().queryByText("Pinterest")).toBeNull());

  await userEvent.click(await button("It is in neither place"));
  const onX = where().getByText("X", { selector: "strong" }).closest("li") as HTMLElement;
  expect(document.activeElement).toBe(onX);
  const live = onX.querySelector("[aria-live]");
  expect(live?.textContent).toMatch(/Acme.*Piggy does not know if it was published$/);
  await act(() =>
    receive("delivery", deliveryLike({ post: id, channel: x, state: "failed", content }), row),
  );
  await within(onX).findByText("Not published");
  // The same element, so that screen readers notice the change.
  expect(onX.querySelector("[aria-live]")).toBe(live);
  expect(live?.textContent).toContain("Not published");
});

test("only offers another look while Piggy finds out whether a post was taken back", async () => {
  const { id, channels } = await open("Hello", X);
  const unknown = deliveryLike({ post: id, channel: channels[0], state: "unknown" });
  const later = { due_at: now() + 7200, canceling: true, check_at: now() + 600 };
  await act(() => receive("delivery", { ...unknown, ...later }));
  await screen.findByText(/^Piggy looks in Buffer again by itself, and takes the post back/);
  expect(screen.queryByText(/it goes out from there/)).toBeNull();
  expect(screen.queryByRole("button", { name: /there$/ })).toBeNull();
  await userEvent.click(await button("Ask again"));
  expect(fetchMock).toHaveBeenCalledWith("/api/deliveries/check", expect.anything());
});

test("a post that did not go out for an hour can be asked about and taken back", async () => {
  const { id, channels } = await open("Hello", X);
  const stuck = deliveryLike({ post: id, channel: channels[0], requested_at: now() - 3000 });
  const row = await act(() => receive("delivery", stuck));
  await screen.findByText("Going out now");
  expect(screen.queryByRole("button", { name: "Unschedule to edit" })).toBeNull();

  await act(() => receive("delivery", { ...stuck, requested_at: now() - 3700 }, row));
  await screen.findByText(/^Should have gone out/);
  await button("Unschedule to edit");
  await userEvent.click(await button("Ask again"));
  expect(fetchMock).toHaveBeenCalledWith("/api/deliveries/check", expect.anything());
});

test("says that a video waits in the inbox of TikTok", async () => {
  const tiktok = channelLike({ service: "postiz", platform: "tiktok" });
  const { id, channels } = await open("Hello", tiktok);
  const settings = { content_posting_method: "UPLOAD" };
  const sent = { ...content("Hello"), settings };
  const delivery = { post: id, channel: channels[0], state: "published" as const, content: sent };
  await act(() => receive("delivery", deliveryLike({ ...delivery, published_at: now() })));
  await screen.findByText(/^Sent to your TikTok inbox/);
  expect(document.querySelector(".status")?.textContent).not.toContain("Published");
});

test.each([
  ["x", { post_type: "article", article_status: "draft" }, "Saved as a draft on X"],
  ["x", { post_type: "article", article_status: "published" }, "Published"],
  ["wordpress", { status: "pending" }, "Saved as a draft on WordPress"],
  ["wordpress", { status: "publish" }, "Published"],
  ["medium", { publication: "1" }, "Saved as a draft on Medium"],
  // It has a publication of its own, and is out.
  ["hashnode", { publication: "1" }, "Published"],
])("on %s, %o means: %s", async (platform, settings, words) => {
  const { id, channels } = await open("Hello", channelLike({ service: "postiz", platform }));
  const sent = { ...content("Hello"), settings };
  const delivery = { post: id, channel: channels[0], state: "published" as const, content: sent };
  await act(() => receive("delivery", deliveryLike(delivery)));
  await vi.waitFor(() => expect(document.querySelector(".status")?.textContent).toBe(words));
});

test("says so when the draft is not what goes out", async () => {
  const { id, channels } = await open("Hello", X);
  const other = deliveryLike({ post: id, channel: channels[0], content: content("Before") });
  await act(() => receive("delivery", other));
  await screen.findByText("The draft was changed after this. The changes do not go out.");
  within(screen.getByRole("region", { name: "Text for X (Acme)" })).getByText("Before");
  within(screen.getByRole("region", { name: "The draft now, for X (Acme)" })).getByText("Hello");
});

test("a screen reader reads the alt text that goes out, and not a newer one", async () => {
  const { id, channels } = await open("Hello", X);
  const media = newId();
  await receive("media", storedImage("A boar"), media);
  await db.blobs.put({ id: media, blob: new Blob(["bytes"], { type: "image/png" }) });
  const segments = [{ id: newId(), text: "Hello", media: [{ id: media, alt_text: "A pig" }] }];
  const delivery = { post: id, channel: channels[0], content: { segments, settings: {} } };
  await act(() => receive("delivery", deliveryLike(delivery)));
  const texts = await screen.findByRole("region", { name: "Text for X (Acme)" });
  within(texts).getByText("A pig");
  // It would be read out twice if the image had it too.
  await vi.waitFor(() => expect(texts.querySelector("img")?.alt).toBe(""));

  await userEvent.click(screen.getByRole("link", { name: /^Scheduled/ }));
  await screen.findByRole("img", { name: "A pig" });
  expect(screen.queryByRole("img", { name: "A boar" })).toBeNull();
});

test("the list shows what goes out, and not what only the draft has", async () => {
  const { id, channels } = await open("Hello", X);
  const media = newId();
  await receive("media", storedImage("A boar"), media);
  await db.blobs.put({ id: media, blob: new Blob(["bytes"], { type: "image/png" }) });
  const post = { ...NO_POST, channels, segments: [{ ...segment("Draft"), media_ids: [media] }] };
  await receive("post", post, id);
  const other = await receive("post", post);
  const channel = channels[0];
  const segments = [{ id: newId(), text: "", media: [{ id: media, alt_text: "A pig" }] }];
  const image = { segments, settings: {} };
  await act(async () => {
    await receive("delivery", deliveryLike({ post: id, channel, content: content("Hello") }));
    // Below the first one, so its image is there last.
    const delivery = { post: other, channel, content: image, due_at: 4_102_444_800 };
    await receive("delivery", deliveryLike(delivery));
  });
  await userEvent.click(screen.getByRole("link", { name: /^Scheduled/ }));
  await screen.findByRole("img", { name: "A pig" });
  const cards = [...document.querySelectorAll(".post-card .preview")];
  expect(cards.map(({ textContent }) => textContent)).toEqual(["Hello", "Image: A pig"]);
  expect(screen.getAllByRole("img")).toHaveLength(1);
});

test("shows the title of an article, also if only the title is different", async () => {
  const { id, channels } = await open("Hello", { ...MASTODON, platform: "devto" }, X, LINKEDIN);
  const { segments } = content("Hello");
  for (const [index, settings] of [{ title: "Pigs" }, { title: "Cows" }, {}].entries()) {
    const delivery = { post: id, channel: channels[index], content: { segments, settings } };
    await act(() => receive("delivery", deliveryLike(delivery)));
  }
  const devto = await screen.findByRole("region", { name: "Text for Dev.to (Bakery)" });
  within(devto).getByRole("heading", { name: "Pigs" });
  const x = await screen.findByRole("region", { name: "Text for X (Acme)" });
  within(x).getByRole("heading", { name: "Cows" });
  const linkedin = await screen.findByRole("region", { name: "Text for LinkedIn (Acme Inc)" });
  expect(within(linkedin).getAllByRole("heading")).toHaveLength(1);
});

test("says that a draft of an article is still at the network", async () => {
  const { id, channels } = await open("Hello", { ...MASTODON, platform: "devto" });
  const url = "https://dev.to/bakery/hello-temp-slug-1/edit";
  const failed = deliveryLike({ post: id, channel: channels[0], state: "failed" });
  const row = await act(() => receive("delivery", { ...failed, draft: { id: "1", url } }));
  await screen.findByText(/^There is a draft of it on Dev.to, which becomes the post/);
  expect(screen.getByRole("link", { name: "Open the draft" }).getAttribute("href")).toBe(url);

  await act(() => receive("delivery", { ...failed, draft: { id: "1", url: null } }, row));
  await vi.waitFor(() => expect(screen.queryByRole("link", { name: /draft/ })).toBeNull());
  screen.getByText(/^There is a draft of it on Dev.to/);
  await act(() => receive("delivery", failed, row));
  await vi.waitFor(() => expect(screen.queryByText(/^There is a draft of it/)).toBeNull());

  const canceled = { ...failed, state: "canceled" as const };
  await act(() => receive("delivery", { ...canceled, draft: { id: "1", url } }, row));
  await screen.findByText(/^There is a draft of it on Dev.to/);
  within(screen.getByRole("region", { name: "Where it is" })).getByText("Taken back");
  screen.getByRole("link", { name: "Open the draft" });

  const chip = screen.getByRole("checkbox", { name: /Dev.to/ });
  await userEvent.click(chip);
  await vi.waitFor(() => expect(screen.queryByText("Taken back")).toBeNull());
  await userEvent.click(chip);
  await screen.findByText("Taken back");
  await act(() => receive("delivery", canceled, row));
  await vi.waitFor(() => expect(screen.queryByText("Taken back")).toBeNull());
});

test("leads to a post in WordPress that somebody made private there", async () => {
  const { id, channels } = await open("Hello", { ...MASTODON, platform: "wordpress" });
  const url = "https://blog.example/wp-admin/post.php?post=1&action=edit";
  const unclear = deliveryLike({ post: id, channel: channels[0], state: "unknown" });
  const row = await act(() => receive("delivery", { ...unclear, draft: { id: "1", url } }));
  const link = await screen.findByRole("link", { name: "Open on WordPress" });
  expect(link.getAttribute("href")).toBe(url);

  // Another version is online, and that is what the user has to look at.
  const other = { ...unclear, url: "https://blog.example/hello/", draft: { id: "1", url } };
  await act(() => receive("delivery", other, row));
  await vi.waitFor(() => {
    const links = screen.getAllByRole("link", { name: "Open on WordPress" });
    expect(links.map((one) => one.getAttribute("href"))).toEqual([other.url]);
  });
});

test("shows a change that arrived after the post was published", async () => {
  const { id, channels } = await open("Hello", X);
  const [channel] = channels;
  const out = { post: id, channel, state: "published", published_at: now() } as const;
  const row = await act(() =>
    receive("delivery", deliveryLike({ ...out, content: content("Hello") })),
  );
  await screen.findByRole("region", { name: "Text for X (Acme)" });
  expect(screen.queryByText(/^The draft was changed/)).toBeNull();
  expect(screen.queryByRole("region", { name: /^The draft/ })).toBeNull();

  await act(() => receive("delivery", deliveryLike({ ...out, content: content("Before") }), row));
  await screen.findByText("The draft was changed after this. The changes were not published.");
  within(screen.getByRole("region", { name: "Text for X (Acme)" })).getByText("Before");
  within(screen.getByRole("region", { name: "The draft now, for X (Acme)" })).getByText("Hello");
});

test("nothing that a published post has can be deleted unseen", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  const [x = "", linkedin = ""] = channels;
  const own = segment("Only for X");
  const variantOf = (segments: Segment[]) => ({ segments, settings: {}, reminder: null });
  const post: Post = {
    ...NO_POST,
    segments: [segment("For nobody")],
    channels: [x],
    variants: { [x]: variantOf([own]), [linkedin]: variantOf([segment("For later")]) },
    copies: [{ id: newId(), of: own.id, text: "These words lost" }],
  };
  await act(async () => {
    await receive("post", post, id);
    const out = { post: id, state: "published", published_at: now() } as const;
    await receive("delivery", deliveryLike({ ...out, channel: x, content: content("Only for X") }));
  });
  const shared = await screen.findByRole("region", { name: "The shared text" });
  expect(shared.textContent).toContain("It was not published.For nobody");
  within(screen.getByRole("region", { name: /^The text for LinkedIn/ })).getByText("For later");
  within(screen.getByRole("complementary", { name: "Other version" })).getByText(
    "These words lost",
  );
  // It was like this before the post went out.
  expect(screen.queryByText(/^The draft was changed/)).toBeNull();
  expect(screen.queryByRole("button", { name: "Use this version" })).toBeNull();
});

test("shows the text of a channel that is not chosen any more", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  const [x = "", linkedin = ""] = channels;
  const [shared = segment("")] = (await storedPost(id))?.segments ?? [];
  const own = segment("Written on the laptop");
  const variant = (segments: Segment[]) => ({ segments, settings: {}, reminder: null });
  const post: Post = {
    ...NO_POST,
    segments: [shared],
    channels: [x],
    variants: { [x]: variant([segment("Only for X")]), [linkedin]: variant([own]) },
    copies: [{ id: newId(), of: own.id, text: "These words lost" }],
  };
  await act(() => receive("post", post, id));
  const text = await screen.findByRole("region", { name: /^The text for LinkedIn/ });
  expect(text.textContent).toContain("This channel is not chosen, so the text is not published.");
  within(text).getByText("Written on the laptop");
  within(screen.getByRole("complementary", { name: "Other version" })).getByText(
    "These words lost",
  );
  // This one has a tab.
  expect(screen.queryByText("Only for X")).toBeNull();
});

test("shows the text of a channel that is not chosen even if it was not published before", async () => {
  const { id, channels } = await open("New words", X, LINKEDIN);
  const [x = "", linkedin = ""] = channels;
  const [shared = segment("")] = (await storedPost(id))?.segments ?? [];
  const variants = { [linkedin]: { segments: [segment("Old")], settings: {}, reminder: null } };
  await act(async () => {
    await receive("post", { ...NO_POST, segments: [shared], channels: [x], variants }, id);
    const failed = { post: id, channel: x, state: "failed", content: content("Old") } as const;
    await receive("delivery", deliveryLike(failed));
  });
  within(await screen.findByRole("region", { name: /^The text for LinkedIn/ })).getByText("Old");
});

test("shows what changed on a channel that is out while others can be edited", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  const [x = ""] = channels;
  const [shared = segment("")] = (await storedPost(id))?.segments ?? [];
  const own = segment("Changed on the laptop");
  const copies = [
    { id: newId(), of: own.id, text: "Lost on X" },
    { id: newId(), of: shared.id, text: "Lost for all" },
  ];
  const variants = { [x]: { segments: [own], settings: {}, reminder: null } };
  await act(async () => {
    await receive("post", { ...NO_POST, segments: [shared], channels, variants, copies }, id);
    const out = { post: id, channel: x, state: "published", published_at: now() } as const;
    await receive("delivery", deliveryLike({ ...out, content: content("Before") }));
  });
  const draft = await screen.findByRole("region", { name: "The draft now, for X (Acme)" });
  within(draft).getByText("Changed on the laptop");
  expect(screen.queryByRole("region", { name: "The shared text" })).toBeNull();
  expect(textbox().value).toBe("Hello");
  expect(screen.getAllByText(/^Lost/).map(({ textContent }) => textContent)).toEqual([
    "Lost on X",
    "Lost for all",
  ]);
});

test("a text that went out on another channel later is not a lost change", async () => {
  const { id, channels } = await open("Hello", X, LINKEDIN);
  const out = { post: id, state: "published", published_at: now() } as const;
  const [x, linkedin] = channels;
  await act(async () => {
    await receive("delivery", deliveryLike({ ...out, channel: x, content: content("Before") }));
    await receive(
      "delivery",
      deliveryLike({ ...out, channel: linkedin, content: content("Hello") }),
    );
  });
  await screen.findByRole("region", { name: "Text for LinkedIn (Acme Inc)" });
  screen.getByRole("region", { name: "Text for X (Acme)" });
  expect(screen.queryByText(/^The draft was changed/)).toBeNull();
});

test("what is typed while a subreddit is looked up stays, and the focus follows", async () => {
  const { id, channels } = await open("Hello", REDDIT);
  let answer = (_: Response) => {};
  fetchMock.mockImplementation(async (path, init) => {
    if (!path.endsWith("/lookup")) {
      return session("signed_in");
    }
    const { tool, data } = JSON.parse(String(init.body));
    return tool === "subreddits"
      ? Response.json({ output: [{ id: "1", name: data.word }] })
      : new Promise((resolve) => {
          answer = resolve;
        });
  });
  const allowed = () => Response.json({ output: { allow: ["self"] } });
  const search = async (label: string, name: string) => {
    await userEvent.type(await screen.findByLabelText(label), name);
    await userEvent.click(await button("Search"));
    await userEvent.click(await button(name));
  };
  const community = (name: string) => screen.findByRole("region", { name });

  await userEvent.click(await tab(/^Reddit/));
  await search("Find one", "pigs");
  await act(async () => answer(allowed()));
  const pigs = await community("pigs");
  expect(pigs.contains(document.activeElement)).toBe(true);

  await search("Add another one", "farms");
  const title = within(pigs).getByLabelText(/^Title/);
  await userEvent.type(title, "Pig of the week");
  await act(async () => answer(allowed()));
  await community("farms");
  expect(document.activeElement).toBe(title);
  await vi.waitFor(async () => {
    const { settings } = (await storedPost(id))?.variants[channels[0] ?? ""] ?? {};
    expect(settings?.subreddit).toMatchObject([
      { value: { subreddit: "pigs", title: "Pig of the week" } },
      { value: { subreddit: "farms", type: "self" } },
    ]);
  });
});

test("Reddit is asked once what a subreddit demands", async () => {
  const { id, channels } = await open("Hello", REDDIT);
  const answers = [
    Response.json({ error: "Postiz is busy." }, { status: 502 }),
    Response.json({ output: { flairs: [{ id: "1", name: "Farm" }], is_flair_required: true } }),
  ];
  const asked: string[] = [];
  fetchMock.mockImplementation(async (path, init) => {
    if (!path.endsWith("/lookup")) {
      return session("signed_in");
    }
    const { tool } = JSON.parse(String(init.body));
    asked.push(tool);
    const found = Response.json({ output: [{ id: "1", name: "pigs" }] });
    return tool === "subreddits" ? found : (answers.shift() ?? Response.error());
  });
  await userEvent.click(await tab(/^Reddit/));
  await userEvent.type(await screen.findByLabelText("Find one"), "pigs");
  await userEvent.click(await button("Search"));
  await userEvent.click(await button("pigs"));
  // Without an answer, nobody knows what to fill in.
  await screen.findByText("Postiz is busy.");
  expect(screen.queryByRole("region", { name: "pigs" })).toBeNull();

  await userEvent.click(await button("pigs"));
  const pigs = await screen.findByRole("region", { name: "pigs" });
  // Not "Flair (optional)".
  await within(pigs).findByLabelText("Flair");
  expect(asked).toEqual(["subreddits", "restrictions", "restrictions"]);
  const { settings } = (await storedPost(id))?.variants[channels[0] ?? ""] ?? {};
  expect(settings?.subreddit).toMatchObject([{ value: { is_flair_required: true } }]);
});

test("the form shows every setting that goes out", async () => {
  const { id, channels } = await open(
    "Hello",
    REDDIT,
    channelLike({ service: "postiz", platform: "googlebusiness" }),
    channelLike({ platform: "googlebusiness" }),
  );
  // Postiz does not know the flair any more.
  fetchMock.mockImplementation(async (path) =>
    path.endsWith("/lookup") ? Response.json({ output: { flairs: [] } }) : session("signed_in"),
  );
  const flair = { id: "1", name: "Farm" };
  const all = [
    { subreddit: [{ value: { subreddit: "pigs", title: "A pig", type: "self", flair } }] },
    { topicType: "EVENT", eventStartDate: "2026-02-30", eventEndDate: "2026-03-02" },
    { type: "event", detailsEvent: { startDate: "In spring", endDate: "2026-03-01T10:00:00Z" } },
  ];
  for (const [index, settings] of all.entries()) {
    await act(() => saveSettings(db, id, channels[index] ?? "", { settings }));
  }
  const [, reddit, postiz, buffer] = await screen.findAllByRole("tab");
  const show = async (tab?: HTMLElement) => userEvent.click(tab as HTMLElement);
  await show(reddit);
  const select = await screen.findByLabelText<HTMLSelectElement>(/^Flair/);
  expect(select.selectedOptions[0]?.textContent).toBe("Farm");
  const input = (path: string) =>
    document.querySelector<HTMLInputElement>(`[data-setting="${path}"] input`);
  await show(postiz);
  expect(input("eventStartDate")?.value).toBe("2026-02-30");
  expect(input("eventStartDate")?.type).toBe("text");
  expect(input("eventEndDate")?.type).toBe("date");
  await show(buffer);
  expect(input("detailsEvent.startDate")?.value).toBe("In spring");
  expect(input("detailsEvent.endDate")?.type).toBe("datetime-local");
});

test("says that Telegram posts keep the Markdown as typed", async () => {
  await open("**Hello**", TELEGRAM);
  await userEvent.click(await tab(/^Telegram/));
  const settings = within(await screen.findByRole("region", { name: /^Settings for Telegram/ }));
  settings.getByText(/^Piggy sends plain text to Telegram\./);
});

test("says before a post goes out what Discord does with the text", async () => {
  await open("Hello @everyone", DISCORD);
  await userEvent.click(await tab(/^Discord/));
  const settings = within(await screen.findByRole("region", { name: /^Settings for Discord/ }));
  settings.getByText(/^Discord reads the text as Markdown.* @everyone .* notify nobody\.$/);
  settings.getByRole("checkbox", { name: "Send it without a sound" });
});

test("the same problem at two places is two problems", async () => {
  const { id, channels } = await open("Hello", REDDIT);
  const subreddit = ["pigs", "farms"].map((name) => ({ value: { subreddit: name, type: "self" } }));
  await act(() => saveSettings(db, id, channels[0] ?? "", { settings: { subreddit } }));
  await userEvent.click(await button("Publish now on Reddit"));
  const problems = await screen.findAllByRole("button", { name: /^Reddit \(Acme\): .*title/ });
  expect(problems).toHaveLength(2);
  await userEvent.click(problems[1] as HTMLElement);
  const farms = await screen.findByRole("region", { name: "farms" });
  expect(farms.contains(document.activeElement)).toBe(true);
});

test("the focus follows into a new subreddit in Safari too", async () => {
  await open("Hello", REDDIT);
  let answer = (_: Response) => {};
  fetchMock.mockImplementation(async (path, init) => {
    if (!path.endsWith("/lookup")) {
      return session("signed_in");
    }
    return JSON.parse(String(init.body)).tool === "subreddits"
      ? Response.json({ output: [{ id: "1", name: "pigs" }] })
      : new Promise((resolve) => {
          answer = resolve;
        });
  });
  await userEvent.click(await tab(/^Reddit/));
  await userEvent.type(await screen.findByLabelText("Find one"), "pigs");
  await userEvent.click(await button("Search"));
  const pigs = await button("pigs");
  await userEvent.click(pigs);
  // It does not focus a button on a click, but what is around it.
  act(() => pigs.closest("fieldset")?.focus());
  await act(async () => answer(Response.json({ output: { allow: ["self"] } })));
  const community = await screen.findByRole("region", { name: "pigs" });
  expect(document.activeElement?.tagName).toBe("INPUT");
  expect(community.contains(document.activeElement)).toBe(true);
});

test("the focus stays at the subreddits when one is removed", async () => {
  const { id, channels } = await open("Hello", REDDIT);
  const subreddit = ["pigs", "farms"].map((name) => ({ value: { subreddit: name, type: "self" } }));
  await act(() => saveSettings(db, id, channels[0] ?? "", { settings: { subreddit } }));
  await userEvent.click(await tab(/^Reddit/));
  for (const name of ["pigs", "farms"]) {
    const community = await screen.findByRole("region", { name });
    await userEvent.click(within(community).getByRole("button", { name: "Remove" }));
    await vi.waitFor(() => expect(screen.queryByRole("region", { name })).toBeNull());
    expect(document.activeElement?.tagName).toBe("FIELDSET");
    expect(document.activeElement?.contains(screen.getByRole("searchbox"))).toBe(true);
  }
});

test("the focus goes to the choice when the user asks for its list again", async () => {
  const tools = [{ name: "boards", description: "", params: [] }];
  await open("Hello", channelLike({ service: "postiz", platform: "pinterest", tools }));
  let answer = Response.json({ error: "Postiz is busy." }, { status: 502 });
  fetchMock.mockImplementation(async (path) =>
    path.endsWith("/lookup") ? answer : session("signed_in"),
  );
  await userEvent.click(await tab(/^Pinterest/));
  await screen.findByText("Postiz is busy.");
  answer = Response.json({ output: [{ id: "1", name: "Barns" }] });
  await userEvent.click(await button("Try again"));
  const board = screen.getByLabelText("Board");
  expect(document.activeElement).toBe(board);
  await within(board).findByRole("option", { name: "Barns" });
});

test.each([
  ["Draft", "Drafts", { state: "failed" }],
  ["Post", "Scheduled", { state: "unknown" }],
  ["Scheduled post", "Scheduled", { state: "scheduled", due_at: now() + 7200 }],
  ["Scheduled post", "Scheduled", { state: "unknown", due_at: now() - 60 }],
  ["Published post", "Published", { state: "published" }],
] as const)("the page is called %s, and belongs to %s, for %o", async (title, list, delivery) => {
  const { id, channels } = await open("Hello", X);
  const nav = within(screen.getByRole("navigation"));
  const current = () =>
    nav.getAllByRole("link").filter((link) => link.getAttribute("aria-current") === "page");
  await vi.waitFor(() => expect(current().map((link) => link.textContent)).toEqual(["Drafts"]));
  await act(() =>
    receive("delivery", deliveryLike({ post: id, channel: channels[0], ...delivery })),
  );
  await screen.findByRole("heading", { level: 1, name: title });
  await vi.waitFor(() =>
    expect(current().map((link) => link.textContent)).toEqual([expect.stringMatching(`^${list}`)]),
  );
});

test("every post is on the page where it belongs", async () => {
  const x = await receive("channel", X);
  const posts = [
    ["Failed", { state: "failed", error: "No." }],
    ["Out now", { state: "scheduled" }],
    ["Not yet", { state: "scheduled", due_at: now() + 86_400 }],
    ["Done", { state: "published", published_at: now() - 60, url: "https://x.example/1" }],
  ] as const;
  for (const [text, delivery] of posts) {
    const id = newId();
    await savePost(db, id, [], [segment(text)]);
    await addChannel(db, id, x, {});
    await sendAll();
    const row = deliveryLike({ post: id, channel: x, content: content(text), ...delivery });
    await receive("delivery", row);
  }
  await savePost(db, newId(), [], [segment("Just a draft")]);

  show("/scheduled");
  const attention = await screen.findByRole("region", { name: "Needs attention" });
  expect(attention.textContent).toMatch(/Failed.*X \(Acme\): Not published.*No\./);
  within(screen.getByRole("region", { name: "Going out" })).getByText("Out now");
  within(screen.getByRole("region", { name: "Scheduled" })).getByText("Not yet");
  expect(screen.queryByText("Done")).toBeNull();

  const nav = within(screen.getByRole("navigation"));
  await nav.findByRole("link", { name: /^Scheduled.*1/ });
  await userEvent.click(nav.getByRole("link", { name: "Published" }));
  await screen.findByText("Done");
  expect(screen.getByRole("link", { name: "Open on X" }).getAttribute("href")).toBe(
    "https://x.example/1",
  );
  expect(screen.queryByText("Not yet")).toBeNull();

  await userEvent.click(nav.getByRole("link", { name: "Drafts" }));
  await screen.findByText("Just a draft");
  screen.getByText("Failed");
  expect(screen.queryByText("Not yet")).toBeNull();
  expect(screen.queryByText("Done")).toBeNull();
});

/** Shows a post that went out to these channels. Returns what the page says then, line by line. */
async function showPublished(...channels: [Channel, Partial<Delivery>][]) {
  const post = await receive("post", { ...NO_POST, segments: [segment("Hello")] });
  for (const [channel, delivery] of channels) {
    const id = await receive("channel", channel);
    const out = { post, channel: id, state: "published", content: content("Hello") } as const;
    await receive("delivery", deliveryLike({ ...out, ...delivery }));
  }
  show("/published");
  return () =>
    screen.queryAllByText(/: Published /).map((line) => ({
      line: line.textContent,
      links: within(line.parentElement as HTMLElement)
        .queryAllByRole("link")
        .map((link) => [link.textContent, link.getAttribute("href")]),
    }));
}

test("channels with a post from the same time share one line, and each has its link below", async () => {
  const [before, later] = [now() - 3600, now() - 60];
  const lines = await showPublished(
    [MASTODON, { published_at: before, url: "https://mastodon.example/1" }],
    [BLUESKY, { published_at: before, url: "https://bluesky.example/1" }],
    [X, { published_at: before }],
    [DEVTO, { published_at: later, url: "https://dev.example/1" }],
  );
  await vi.waitFor(() =>
    expect(lines()).toEqual([
      {
        line: `Mastodon (Bakery), Bluesky (Bakery) and X (Acme): Published ${formatTime(before)}`,
        links: [
          ["Open on Mastodon", "https://mastodon.example/1"],
          ["Open on Bluesky", "https://bluesky.example/1"],
        ],
      },
      {
        line: `Dev.to (Bakery): Published ${formatTime(later)}`,
        links: [["Open on Dev.to", "https://dev.example/1"]],
      },
    ]),
  );
});

test("the links to two accounts on the same platform can be told apart", async () => {
  const published_at = now() - 3600;
  const lines = await showPublished(
    [MASTODON, { published_at, url: "https://mastodon.example/1" }],
    [
      { ...MASTODON, name: "Café" },
      { published_at, url: "https://mastodon.example/2" },
    ],
    [X, { published_at, url: "https://x.example/1" }],
    // Without a link, it is still not clear which of the two the other link is for.
    [{ ...X, name: "Café" }, { published_at }],
    [BLUESKY, { published_at, url: "https://bluesky.example/1" }],
  );
  await vi.waitFor(() =>
    expect(lines().map(({ links }) => links)).toEqual([
      [
        ["Open on Mastodon (Bakery)", "https://mastodon.example/1"],
        ["Open on Mastodon (Café)", "https://mastodon.example/2"],
        ["Open on X (Acme)", "https://x.example/1"],
        ["Open on Bluesky", "https://bluesky.example/1"],
      ],
    ]),
  );
});

test("what waits for the connection can be seen and cancelled", async () => {
  const { id } = await open("Hello", X);
  await userEvent.click(await button("Publish now on X"));
  await screen.findByText("Waiting to be sent");
  const nav = within(screen.getByRole("navigation"));
  await userEvent.click(nav.getByRole("link", { name: /^Scheduled/ }));
  const waiting = await screen.findByRole("region", { name: "Waiting to be sent" });
  await userEvent.click(within(waiting).getByRole("link", { name: "Hello" }));
  await userEvent.click(await button("Cancel"));
  await screen.findByRole("textbox", { name: "Text" });
  expect(await published()).toEqual([]);
  expect((await storedPost(id))?.segments[0]?.text).toBe("Hello");
});
