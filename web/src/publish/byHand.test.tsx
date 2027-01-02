import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { type Delivery, db, getRow, NO_CHANNELS, type Row, rowsOf, view } from "../sync/db";
import { newId } from "../sync/ids";
import { reschedule } from "../sync/mutations";
import {
  closeBrowser,
  fetchMock,
  openBrowser,
  rememberSignedIn,
  session,
  storedImage,
} from "../testing";
import { channelLike, deliveryLike, receive } from "./testing";
import { now } from "./time";

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
});
afterEach(closeBrowser);
afterEach(() => vi.unstubAllGlobals());

const byHand = { service: "direct", reminders: "always", default_reminder: true } as const;
const LINKEDIN = channelLike({ ...byHand, platform: "linkedin", name: "Bakery", handle: null });
const X = channelLike({ ...byHand, platform: "x", name: "Bakery", handle: null });
const INSTAGRAM = channelLike({ ...byHand, platform: "instagram", name: "Bakery", handle: null });
const MASTODON = channelLike({ service: "direct", platform: "mastodon", name: "Bakery" });
const PAGE = "https://www.linkedin.com/feed/update/1";

const text = (text: string, ...files: { id: string; alt_text: string }[]) => ({
  id: newId(),
  text,
  media: files,
});

/** A post that is on its way to a channel. It is time to publish it, unless something else is said. */
async function waiting(channel = LINKEDIN, delivery: Partial<Delivery> = {}) {
  const { content = { segments: [text("Fresh bread")], settings: {} } } = delivery;
  const segments = content.segments.map(({ id, text, media }) => ({
    id,
    text,
    media_ids: media.map(({ id }) => id),
  }));
  const to = await receive("channel", channel);
  const post = await receive("post", {
    segments,
    copies: [],
    deleted_at: null,
    ...NO_CHANNELS,
    channels: [to],
  });
  const asked = { state: "unknown", reminder: true, requested_at: now(), ...delivery } as const;
  const row = await receive("delivery", deliveryLike({ post, channel: to, ...asked, content }));
  return { post, channel: to, row };
}

async function image(alt_text = "", mime = "image/png", content = "bread") {
  const id = await receive("media", { ...storedImage(alt_text), mime });
  await db.blobs.put({ id, blob: new File([content], "IMG_1", { type: mime }) });
  return { id, alt_text };
}

interface Written {
  first?: string;
  /** There is an image for each of them. */
  alt?: string[];
  posts?: number;
  comment?: string;
}

/** Opens a post that is due. */
async function showPost(channel: typeof LINKEDIN, post: Written) {
  const { first = "Fresh bread", alt = [], posts = 1, comment } = post;
  const images = await Promise.all(alt.map((alt_text) => image(alt_text)));
  const others = Array.from({ length: posts - 1 }, () => text("And cake"));
  const segments = [text(first, ...images), ...others];
  const settings = comment ? { firstComment: comment } : {};
  open((await waiting(channel, { content: { segments, settings } })).post);
}

/** A draft for some channels. */
const draft = (...channels: string[]) =>
  receive("post", {
    segments: [{ id: newId(), text: "Fresh bread", media_ids: [] }],
    copies: [],
    deleted_at: null,
    ...NO_CHANNELS,
    channels,
  });

/** What a browser has, or not. */
function give(news: Partial<Pick<Navigator, "share" | "canShare" | "clipboard">>) {
  const get = (old: Navigator, name: keyof Navigator) =>
    Reflect.get(name in news ? news : old, name);
  vi.stubGlobal("navigator", new Proxy(navigator, { get }));
}

function clipboard() {
  const writeText = vi.fn<(text: string) => Promise<void>>(async () => {});
  give({ clipboard: { writeText } as Partial<Clipboard> as Clipboard });
  return writeText;
}

/** Returns a function that waits until the page has read the files that are on this device. */
function watchFiles() {
  const read = vi.spyOn(db.blobs, "bulkGet");
  return async () => {
    await vi.waitFor(() => expect(read).toHaveBeenCalled());
    await act(() => Promise.all(read.mock.results.map(({ value }) => value)));
  };
}

/** A phone with a share sheet. */
function phone(canShare: (data?: ShareData) => boolean = () => true) {
  const share = vi.fn<(data?: ShareData) => Promise<void>>(async () => {});
  give({ share, canShare });
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: query === "(pointer: coarse)" }));
  return share;
}

function show(path: string) {
  history.replaceState(null, "", path);
  render(<App />);
}

const open = (post: string) => show(`/drafts/${post}`);
const button = (name: string | RegExp) => screen.findByRole("button", { name });
const place = async () => within(await screen.findByRole("region", { name: "Where it is" }));

/** What the browser tells the server. */
async function said() {
  const entries = await db.outbox.toArray();
  return entries.map(({ change }) => change);
}

async function change(row: string, news: Partial<Delivery>) {
  const rows = (await rowsOf(db, "delivery").toArray()) as Row<"delivery">[];
  const delivery = rows.map(view)[0] as Delivery;
  await act(() => receive("delivery", { ...delivery, ...news }, row));
}

test("everything for a post is there to copy and to save", async () => {
  // It also puts a clipboard into the browser.
  const user = userEvent.setup();
  const [bread, cake] = [await image("A loaf", "image/jpeg"), await image()];
  const segments = [text("Fresh bread\n\nEvery day", bread), text("And cake", cake)];
  const { post } = await waiting(X, { content: { segments, settings: {} } });
  open(post);
  const item = await place();
  await item.findByText("Waiting for you to post it");
  item.getByText("by hand", { exact: false });
  item.getByText("Publish this on X, and then say here that it is there.");
  for (const [label, content] of [
    ["Text of Post 1 of 2", "Fresh bread\n\nEvery day"],
    ["Alt text of image 1", "A loaf"],
    ["Text of Post 2 of 2", "And cake"],
  ]) {
    await user.click(item.getByRole("button", { name: `Copy: ${label}` }));
    expect(await navigator.clipboard.readText()).toBe(content);
  }
  expect(item.queryByRole("button", { name: "Copy: Alt text of image 2" })).toBeNull();
  const link = (name: string) => item.findByRole<HTMLAnchorElement>("link", { name });
  expect((await link("Download image 1")).download).toBe("piggy-1.jpg");
  expect((await link("Download image 2")).download).toBe("piggy-2.png");
  // The text is there once, and Piggy does not ask whether it is on X already.
  expect(screen.getAllByText("And cake")).toHaveLength(1);
  expect(screen.queryByText(/Piggy does not publish it again/)).toBeNull();
});

test("says what is special about a post on Instagram", async () => {
  const settings = { type: "reel", firstComment: "Recipe: example.com" };
  const { post } = await waiting(INSTAGRAM, {
    content: { segments: [text("Fresh bread")], settings },
  });
  open(post);
  await screen.findByText(/^Publish this on Instagram as a reel, and then/);
  await button("Copy: First comment");
  screen.getByText("Recipe: example.com");
});

test("the user says that a post is published, and where", async () => {
  const { post, channel, row } = await waiting();
  open(post);
  const link = await screen.findByLabelText<HTMLInputElement>("Link to the post (optional)");
  // Every page that shows the post would have a link to it.
  for (const wrong of ["javascript:alert(1)", "bakery"]) {
    await userEvent.clear(link);
    await userEvent.type(link, wrong);
    await userEvent.click(await button("Mark as posted"));
    expect(link.validity.valid).toBe(false);
    expect(await said()).toEqual([]);
  }
  await userEvent.clear(link);
  await userEvent.type(link, ` ${PAGE} `);
  const before = Date.now();
  await userEvent.click(await button("Mark as posted"));
  await screen.findByText("Marked as posted");
  expect(screen.queryByRole("button", { name: "Mark as posted" })).toBeNull();
  // The button is gone, and the focus has to stay near.
  expect(document.activeElement?.tagName).toBe("LI");
  const [answer] = await said();
  expect(answer).toMatchObject({
    type: "resolve_delivery",
    post,
    channel,
    published: true,
    url: PAGE,
  });
  expect(answer).toHaveProperty("requested_at", expect.any(Number));
  expect((answer as { requested_at: number }).requested_at).toBeGreaterThanOrEqual(before);

  await act(() => db.outbox.clear());
  await change(row, { state: "published", published_at: now(), url: PAGE });
  await (await place()).findByText(/^Published /);
  const there = await screen.findByRole("link", { name: "Open on LinkedIn" });
  expect(there.getAttribute("href")).toBe(PAGE);
});

test("the link is optional, and the user can also decide against a post", async () => {
  const { post } = await waiting();
  open(post);
  await userEvent.click(await button("Mark as posted"));
  await screen.findByText("Marked as posted");
  expect((await said())[0]).not.toHaveProperty("url");

  await act(() => db.outbox.clear());
  await userEvent.click(await button("Do not post it now"));
  await screen.findByText("Being taken back");
  expect(await said()).toMatchObject([{ type: "unschedule", post }]);
});

test("a browser knows without the server that it is time", async () => {
  const later = { state: "pending", due_at: now() + 7200, check_at: now() + 7200 } as const;
  const { post, row } = await waiting(LINKEDIN, later);
  open(post);
  await screen.findByText(/^Reminder for /);
  await button("Unschedule to edit");
  await button("Change time");
  expect(screen.queryByRole("button", { name: "Mark as posted" })).toBeNull();
  // Long ago, and it is still not too late.
  await change(row, { due_at: now() - 86_400, check_at: now() - 86_400 });
  await screen.findByText("Waiting for you to post it");
  await button("Mark as posted");
  expect(screen.queryByRole("button", { name: "Unschedule to edit" })).toBeNull();
  expect(screen.queryByText(/Should have gone out/)).toBeNull();
});

test.each([
  ["Post it by hand now", [LINKEDIN]],
  ["Publish now on 2 channels", [LINKEDIN, MASTODON]],
])("a scheduled post can be published by hand at once: %s", async (label, channels) => {
  fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
  const to = await Promise.all(channels.map((channel) => receive("channel", channel)));
  const post = await draft(...to);
  const later = { state: "pending", due_at: now() + 7200, check_at: now() + 7200 } as const;
  for (const [index, channel] of to.entries()) {
    const reminder = channels[index] === LINKEDIN;
    await receive("delivery", deliveryLike({ post, channel, reminder, ...later }));
  }
  open(post);
  await userEvent.click(await button("Change time"));
  await userEvent.click(await screen.findByRole("radio", { name: "Now" }));
  // For the user, it is never too late.
  const isOnlyByHand = channels.length === 1;
  expect(screen.queryByText(/^You are offline, so/) === null).toBe(isOnlyByHand);
  // The page has been open for a moment.
  vi.spyOn(Date, "now").mockReturnValue(Date.now() + 10_000);
  await userEvent.click(await button(label));
  const item = await place();
  await item.findByText("Waiting for you to post it");
  item.getByRole("button", { name: "Mark as posted" });
  // As for any other post that goes out now.
  await vi.waitFor(() =>
    expect(document.activeElement).toBe(screen.getByRole("heading", { level: 1 })),
  );
  expect(item.queryAllByText("Waiting to be sent")).toHaveLength(isOnlyByHand ? 0 : 1);
  expect(await said()).toMatchObject([
    { type: "reschedule", at: null, deliveries: to.map((channel) => ({ channel })) },
  ]);
});

/** What the page says about the text. */
const TEXT = "The text gets copied, too. Paste it there if it is missing.";

test.each<[string, typeof LINKEDIN, Written, string]>([
  ["X", X, {}, TEXT],
  ["X", X, { alt: [""] }, `${TEXT} Also add the image from below.`],
  [
    "X",
    X,
    { alt: ["A loaf"], posts: 2 },
    `${TEXT} Also add the image, the alt text and the other post from below.`,
  ],
  ["X", X, { posts: 3 }, `${TEXT} Also add the other 2 posts from below.`],
  [
    "LinkedIn",
    LINKEDIN,
    { alt: ["A loaf", "A cake"] },
    `${TEXT} Also add the images and the alt texts from below.`,
  ],
  ["LinkedIn", LINKEDIN, { first: " ", alt: [""] }, "Also add the image from below."],
  ["LinkedIn", LINKEDIN, { first: "面".repeat(3000) }, TEXT],
  [
    "Instagram",
    INSTAGRAM,
    { alt: [""], comment: "Recipe" },
    `${TEXT} Also add the image and the first comment from below.`,
  ],
])("on a computer, %s opens with what it takes", async (name, channel, post, hint) => {
  const copied = clipboard();
  // It has a share sheet, too, but not with the networks.
  give({ share: async () => {}, canShare: () => true });
  await showPost(channel, post);
  const main = await screen.findByRole<HTMLAnchorElement>("link", { name: `Open ${name}` });
  expect(main.className).toBe("button");
  expect(main.target).toBe("_blank");
  // Instagram takes no text, and a text can be missing or too long.
  const isFilled = name !== "Instagram" && !post.first;
  expect(new URL(main.href).searchParams.get("text")).toBe(isFilled ? "Fresh bread" : null);
  await screen.findByText(hint);
  expect(screen.queryByRole("button", { name: /^Share/ })).toBeNull();
  await userEvent.click(main);
  const { first = "Fresh bread" } = post;
  // What the user has copied stays if there is nothing else.
  expect(copied.mock.calls).toEqual(first.trim() ? [[first]] : []);
});

test.each<[string, typeof LINKEDIN, Written, string]>([
  [
    "X",
    X,
    { alt: ["A loaf"] },
    `Choose X in the list that opens. ${TEXT} Also add the alt text from below. If X is not in the list, use “Open X” and add the image yourself.`,
  ],
  [
    "LinkedIn",
    LINKEDIN,
    {},
    `Choose LinkedIn in the list that opens. ${TEXT} If LinkedIn is not in the list, use “Open LinkedIn”.`,
  ],
  [
    "Instagram",
    INSTAGRAM,
    { alt: ["", ""], comment: "Recipe" },
    `Choose Instagram in the list that opens. ${TEXT} Also add the first comment from below. If Instagram is not in the list, use “Open Instagram” and add the images yourself.`,
  ],
])("on a phone, the app of %s gets what it takes", async (name, channel, post, hint) => {
  const copied = clipboard();
  const share = phone();
  await showPost(channel, post);
  const main = await button(`Share to ${name}`);
  expect(main.className).toBe("button");
  expect((await screen.findByRole("link", { name: `Open ${name}` })).className).toBe(
    "button secondary",
  );
  await screen.findByText(hint);
  await userEvent.click(main);
  await vi.waitFor(() => expect(share).toHaveBeenCalledOnce());
  expect(copied.mock.calls).toEqual([["Fresh bread"]]);
  // Some apps drop a file or the text if they get both.
  const { files, ...others } = share.mock.calls[0]?.[0] ?? {};
  expect(others).toEqual(post.alt ? {} : { text: "Fresh bread" });
  expect(files?.length).toBe(post.alt?.length);
  await screen.findByText(/The text was copied\. Paste it there/);
  // For a phone without the app.
  await userEvent.click(screen.getByRole("link", { name: `Open ${name}` }));
  await vi.waitFor(() => expect(copied).toHaveBeenCalledTimes(2));
});

test("on a phone, the link is better if the app takes the text, or if there is no share sheet for the files", async () => {
  phone(({ files } = {}) => !files);
  await showPost(X, {});
  const main = await screen.findByRole<HTMLAnchorElement>("link", { name: "Open X" });
  expect([main.className, main.href]).toEqual([
    "button",
    "https://x.com/intent/tweet?text=Fresh%20bread",
  ]);
  cleanup();
  await showPost(LINKEDIN, { alt: [""] });
  const other = await screen.findByRole("link", { name: "Open LinkedIn" });
  expect(other.className).toBe("button");
  await screen.findByText(/Also add the image from below\.$/);
  expect(screen.queryByRole("button", { name: /^Share/ })).toBeNull();
});

test("only says that the text was copied if it was", async () => {
  const copied = clipboard();
  await showPost(LINKEDIN, {});
  const link = await screen.findByRole("link", { name: "Open LinkedIn" });
  await userEvent.click(link);
  await screen.findByText("The text was copied. Paste it there if it is missing.");
  expect(copied.mock.calls).toEqual([["Fresh bread"]]);
  copied.mockRejectedValue(new DOMException("", "NotAllowedError"));
  await userEvent.click(link);
  await screen.findByText("If the text is missing there, take it from below.");
  cleanup();

  // As without HTTPS.
  give({ clipboard: undefined });
  await showPost(INSTAGRAM, { alt: [""] });
  await screen.findByText(
    "If the text is missing there, take it from below. Also add the image from below.",
  );
  await userEvent.click(await screen.findByRole("link", { name: "Open Instagram" }));
  expect(screen.queryByText(/was copied/)).toBeNull();
});

test("the files of each post go to the share sheet of the system", async () => {
  const share = phone(({ files = [] } = {}) => files.every(({ name }) => name.endsWith(".png")));
  const first = text("One", await image(), await image());
  const segments = [first, text("Two", await image()), text("Three", await image("", "a/b"))];
  const { post } = await waiting(X, { content: { segments, settings: {} } });
  open(post);
  const main = await button("Share to X");
  const second = await button("Share image");
  // Only for the files that the browser takes.
  expect(screen.getAllByRole("button", { name: /^Share/ })).toEqual([main, second]);
  await userEvent.click(main);
  await userEvent.click(second);
  await vi.waitFor(() => expect(share).toHaveBeenCalledTimes(2));
  const given = share.mock.calls.map(([data]) =>
    data?.files?.map(({ name, type }) => [name, type]),
  );
  expect(given).toEqual([
    [
      ["piggy-1.png", "image/png"],
      ["piggy-2.png", "image/png"],
    ],
    [["piggy-3.png", "image/png"]],
  ]);
  expect(await share.mock.calls[0]?.[0]?.files?.[0]?.text()).toBe("bread");
});

test("the share sheet opens right after the press, and says why not", async () => {
  const share = phone();
  const areRead = watchFiles();
  await showPost(LINKEDIN, { alt: [""] });
  const main = await button("Share to LinkedIn");
  // Nothing may take time in between, so the image is there before.
  await areRead();
  fireEvent.click(main);
  expect(share).toHaveBeenCalledOnce();
  expect(share.mock.calls[0]?.[0]?.files?.[0]?.name).toBe("piggy-1.png");
  const alert = () => screen.getAllByRole("alert").find((one) => one.textContent !== "");
  // The user closes the sheet.
  share.mockRejectedValueOnce(new DOMException("", "AbortError"));
  await userEvent.click(main);
  await vi.waitFor(() => expect(share).toHaveBeenCalledTimes(2));
  expect(alert()).toBeUndefined();
  // To press it again would not help.
  share.mockRejectedValueOnce(new DOMException("", "NotAllowedError"));
  await userEvent.click(main);
  await vi.waitFor(() =>
    expect(alert()?.textContent).toMatch(/^Your browser does not share this, maybe/),
  );
  await userEvent.click(main);
  await vi.waitFor(() => expect(alert()).toBeUndefined());
});

test("no file is left behind if one of them has to be loaded", async () => {
  const share = phone();
  const id = await receive("media", { ...storedImage(), mime: "video/mp4" });
  const files = [await image(), { id, alt_text: "" }];
  const { post } = await waiting(X, {
    content: { segments: [text("Look", ...files)], settings: {} },
  });
  fetchMock.mockImplementation(async () =>
    Object.assign(session("signed_in"), { blob: async () => new File(["film"], "") }),
  );
  const areRead = watchFiles();
  open(post);
  await screen.findByText(/ and add the files yourself\.$/);
  await areRead();
  await userEvent.click(await button("Share to X"));
  await vi.waitFor(() => expect(share).toHaveBeenCalledOnce());
  const shared = share.mock.calls[0]?.[0]?.files ?? [];
  expect(shared.map(({ name }) => name)).toEqual(["piggy-1.png", "piggy-2.mp4"]);
  expect(await Promise.all(shared.map((file) => file.text()))).toEqual(["bread", "film"]);
});

test("a video comes from the server", async () => {
  const share = phone();
  const media = { ...storedImage(), mime: "video/quicktime" };
  const id = await receive("media", media);
  const segments = [text("Look", { id, alt_text: "" })];
  const { post } = await waiting(LINKEDIN, { content: { segments, settings: {} } });
  let isThere = false;
  fetchMock.mockImplementation(async (path) => {
    if (path !== `/api/media/${id}`) {
      return session("signed_in");
    }
    // The blobs of jsdom do not fit into the files of Node.
    const blob = async () => new File(["film"], "");
    return isThere
      ? Object.assign(new Response(), { blob })
      : Response.json({ error: "No" }, { status: 404 });
  });
  open(post);
  const link = await screen.findByRole<HTMLAnchorElement>("link", { name: "Download video 1" });
  expect([link.getAttribute("href"), link.download]).toEqual([`/api/media/${id}`, "piggy-1.mov"]);
  const loads = () => fetchMock.mock.calls.filter(([path]) => path === `/api/media/${id}`).length;
  // It can be big, so the user has to ask for it.
  const main = await button("Share to LinkedIn");
  expect(loads()).toBe(0);
  await userEvent.click(main);
  await screen.findByText("Piggy could not load the file.");
  isThere = true;
  // That took so long that the browser wants another press.
  share.mockRejectedValueOnce(new DOMException("", "NotAllowedError"));
  await userEvent.click(main);
  await screen.findByText("Everything is ready now. Press the button once more.");
  expect(loads()).toBe(2);
  await userEvent.click(main);
  await vi.waitFor(() => expect(share).toHaveBeenCalledTimes(2));
  expect(loads()).toBe(2);
  const files = share.mock.calls.map(([data]) => data?.files?.[0]?.text());
  expect(await Promise.all(files)).toEqual(["film", "film"]);
});

test("another version of a post starts from the beginning", async () => {
  const share = phone();
  const segment = text("Fresh bread", await image());
  const { post, row } = await waiting(LINKEDIN, { content: { segments: [segment], settings: {} } });
  open(post);
  const link = () => screen.findByLabelText<HTMLInputElement>("Link to the post (optional)");
  await userEvent.type(await link(), PAGE);
  await userEvent.click(await button("Share to LinkedIn"));
  await vi.waitFor(() => expect(share).toHaveBeenCalledOnce());

  // Another device has taken it back, changed it and published it again.
  const media = [await image("", "image/png", "cake")];
  const content = { segments: [{ ...segment, text: "Fresh cake", media }], settings: {} };
  await change(row, { request: newId(), content });
  await screen.findByText("Fresh cake");
  expect((await link()).value).toBe("");
  await userEvent.click(await button("Share to LinkedIn"));
  await vi.waitFor(() => expect(share).toHaveBeenCalledTimes(2));
  const files = share.mock.calls.map(([data]) => data?.files?.[0]?.text());
  expect(await Promise.all(files)).toEqual(["bread", "cake"]);
});

test("a file that is not in the draft any more keeps its type", async () => {
  const share = phone(({ files = [] } = {}) => files.every(({ type }) => type === "image/png"));
  const { post, channel } = await waiting(LINKEDIN, {
    content: { segments: [text("Fresh bread", await image())], settings: {} },
  });
  const segments = [{ id: newId(), text: "Fresh bread", media_ids: [] }];
  const changed = { segments, copies: [], deleted_at: null, ...NO_CHANNELS, channels: [channel] };
  await receive("post", changed, post);
  open(post);
  const link = await screen.findByRole<HTMLAnchorElement>("link", { name: "Download image 1" });
  expect(link.download).toBe("piggy-1.png");
  await userEvent.click(await button("Share to LinkedIn"));
  await vi.waitFor(() => expect(share).toHaveBeenCalledOnce());
});

test("what the user has posted stays so if they stop the rest", async () => {
  fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
  const linkedin = await receive("channel", LINKEDIN);
  const mastodon = await receive("channel", MASTODON);
  open(await draft(linkedin, mastodon));
  await userEvent.click(await button("Publish now on 2 channels"));
  await userEvent.click(await button("Mark as posted"));
  await screen.findByText("Marked as posted");
  await userEvent.click(await button("Cancel"));
  await vi.waitFor(async () =>
    expect(await said()).toMatchObject([
      { type: "publish", deliveries: [{ channel: linkedin }] },
      { type: "resolve_delivery", channel: linkedin },
    ]),
  );
  // Nothing is left to stop or to move.
  await vi.waitFor(() => expect(screen.queryByRole("button", { name: "Cancel" })).toBeNull());
  expect(screen.queryByRole("button", { name: "Change time" })).toBeNull();
});

test("an image that is not here yet is loaded once", async () => {
  const id = await receive("media", storedImage("A loaf"));
  const segments = [text("Fresh bread", { id, alt_text: "A loaf" })];
  const { post } = await waiting(LINKEDIN, { content: { segments, settings: {} } });
  const path = `/api/media/${id}`;
  fetchMock.mockImplementation(async (asked) =>
    asked === path ? new Promise(() => {}) : session("signed_in"),
  );
  open(post);
  await screen.findByText(/^This file is not on this device yet\./);
  const isLoaded = () => fetchMock.mock.calls.filter(([asked]) => asked === path);
  await vi.waitFor(() => expect(isLoaded()).not.toEqual([]));
  expect(isLoaded()).toHaveLength(1);
});

test("a new time that is not confirmed is only about the reminder", async () => {
  fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
  const { post, channel, row } = await waiting(LINKEDIN, {
    state: "pending",
    due_at: now() + 7200,
  });
  const { request } = view(await getRow(db, "delivery", row)) as Delivery;
  await reschedule(db, post, [{ channel, request }], now() + 3600);
  open(post);
  const hint = await screen.findByText(/^The new time is not confirmed yet\./);
  expect(hint.textContent).toMatch(
    /If Piggy does not have it, it reminds you at the old one, .+\.$/,
  );
  expect(hint.textContent).not.toContain("15 minutes");
});

test("the list says what is waiting for the user, and that is no problem", async () => {
  await waiting(LINKEDIN);
  await waiting(X, { state: "pending", due_at: now() - 60 });
  await waiting(MASTODON, { reminder: false });
  show("/scheduled");
  const section = async (name: string) =>
    (await screen.findByRole("region", { name })).querySelectorAll(".deliveries > li");
  const [linkedin, x] = await section("Time to post");
  expect(linkedin?.textContent).toBe("LinkedIn (Bakery): Waiting for you to post it");
  expect(x?.textContent).toBe("X (Bakery): Waiting for you to post it");
  const [mastodon, ...others] = await section("Needs attention");
  expect(mastodon?.textContent).toBe("Mastodon (Bakery): Piggy does not know if it was published");
  expect(others).toEqual([]);
});

test("says nothing offline about a time that is too late", async () => {
  fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
  open(await draft(await receive("channel", LINKEDIN), await receive("channel", MASTODON)));
  await screen.findByText(/^You are offline, so Piggy publishes this when/);
  await userEvent.click(screen.getByRole("radio", { name: "Later" }));
  // For Mastodon.
  await screen.findByText(
    /If that is more than 15 minutes after the time you chose, it asks you again\.$/,
  );
  await userEvent.click(screen.getByRole("checkbox", { name: "Mastodon Bakery" }));
  await vi.waitFor(() => expect(screen.queryByText(/^You are offline, so/)).toBeNull());
  await button("Schedule the reminder");
});

test("the page says before that the user publishes the post", async () => {
  const [linkedin, mastodon] = [
    await receive("channel", LINKEDIN),
    await receive("channel", MASTODON),
  ];
  open(await draft(linkedin));
  await button("Post it by hand now");
  const explanation = () =>
    screen.getByText(/^You publish to/, { selector: "p" }).textContent?.trim();
  const now = "You publish to LinkedIn (Bakery) by hand. Piggy gets everything ready for you";
  expect(explanation()).toBe(`${now}.`);
  await userEvent.click(screen.getByRole("radio", { name: "Later" }));
  await button("Schedule the reminder");
  expect(explanation()).toBe(
    `${now}, and tells you when it is time if you turn on notifications in the settings.`,
  );
  const link = screen.getByText(/^You publish to/, { selector: "p" }).querySelector("a");
  expect(link?.getAttribute("href")).toBe("/settings/general");
  expect(screen.queryByText(/^Piggy publishes to/)).toBeNull();
  // The settings of the channel say it, too.
  await userEvent.click(screen.getByRole("tab", { name: /^LinkedIn/ }));
  await screen.findByText(/^You publish it there by hand\./);

  const both = await draft(linkedin, mastodon);
  act(() => {
    history.pushState(null, "", `/drafts/${both}`);
    dispatchEvent(new PopStateEvent("popstate"));
  });
  await button("Publish now on 2 channels");
  await userEvent.click(screen.getByRole("radio", { name: "Later" }));
  await screen.findByText(/^Piggy publishes to Mastodon \(Bakery\) by itself/);
  expect(explanation()).toContain("You publish to LinkedIn (Bakery) by hand.");
});
