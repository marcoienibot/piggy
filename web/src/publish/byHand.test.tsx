import { act, render, screen, within } from "@testing-library/react";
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

/** A draft for some channels. */
const draft = (...channels: string[]) =>
  receive("post", {
    segments: [{ id: newId(), text: "Fresh bread", media_ids: [] }],
    copies: [],
    deleted_at: null,
    ...NO_CHANNELS,
    channels,
  });

/** Puts a share sheet into the browser. */
function shareSheet(canShare: (data: ShareData) => boolean = () => true) {
  const share = vi.fn<(data: ShareData) => Promise<void>>(async () => {});
  vi.stubGlobal("navigator", Object.assign(Object.create(navigator), { share, canShare }));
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
  expect((await link("Open X")).href).toBe("https://x.com/compose/post");
  // This browser has no share sheet.
  expect(item.queryByRole("button", { name: /^Share/ })).toBeNull();
  // The text is there once, and Piggy does not ask whether it is on X already.
  expect(screen.getAllByText("And cake")).toHaveLength(1);
  expect(screen.queryByText(/Piggy does not publish it again/)).toBeNull();
});

test("says what is special about a post on Instagram", async () => {
  const instagram = channelLike({ ...byHand, platform: "instagram", name: "Bakery" });
  const settings = { type: "reel", firstComment: "Recipe: example.com" };
  const { post } = await waiting(instagram, {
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

test("the files go to the share sheet of the system", async () => {
  const share = shareSheet(({ files = [] }) => files.every(({ name }) => name.endsWith(".png")));
  const segments = [text("One", await image(), await image()), text("Two", await image("", "a/b"))];
  const { post } = await waiting(X, { content: { segments, settings: {} } });
  open(post);
  // Only for the files that the browser takes.
  const button = await screen.findByRole("button", { name: /^Share/ });
  expect(button.textContent).toBe("Share files");
  await userEvent.click(button);
  await vi.waitFor(() => expect(share).toHaveBeenCalledOnce());
  // Some apps drop a text that comes with files.
  const [data] = share.mock.calls[0] ?? [];
  expect(Object.keys(data ?? {})).toEqual(["files"]);
  expect(data?.files?.map(({ name, type }) => [name, type])).toEqual([
    ["piggy-1.png", "image/png"],
    ["piggy-2.png", "image/png"],
  ]);
  expect(await data?.files?.[0]?.text()).toBe("bread");

  // The user closes the sheet.
  share.mockRejectedValueOnce(new DOMException("", "AbortError"));
  await userEvent.click(button);
  await vi.waitFor(() => expect(share).toHaveBeenCalledTimes(2));
  const problem = () => screen.queryByText("The files are ready now. Press the button once more.");
  expect(problem()).toBeNull();
  share.mockRejectedValueOnce(new DOMException("", "NotAllowedError"));
  await userEvent.click(button);
  await vi.waitFor(() => expect(problem()).not.toBeNull());
  await userEvent.click(button);
  await vi.waitFor(() => expect(problem()).toBeNull());
  expect(share).toHaveBeenCalledTimes(4);
});

test("a video comes from the server", async () => {
  const share = shareSheet();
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
  await userEvent.click(await button("Share file"));
  await screen.findByText("Piggy could not load the file.");
  isThere = true;
  await userEvent.click(await button("Share file"));
  await vi.waitFor(() => expect(share).toHaveBeenCalledOnce());
  expect(await share.mock.calls[0]?.[0].files?.[0]?.text()).toBe("film");
});

test("another version of a post starts from the beginning", async () => {
  const share = shareSheet();
  const segment = text("Fresh bread", await image());
  const { post, row } = await waiting(LINKEDIN, { content: { segments: [segment], settings: {} } });
  open(post);
  const link = () => screen.findByLabelText<HTMLInputElement>("Link to the post (optional)");
  await userEvent.type(await link(), PAGE);
  await userEvent.click(await button("Share file"));
  await vi.waitFor(() => expect(share).toHaveBeenCalledOnce());

  // Another device has taken it back, changed it and published it again.
  const media = [await image("", "image/png", "cake")];
  const content = { segments: [{ ...segment, text: "Fresh cake", media }], settings: {} };
  await change(row, { request: newId(), content });
  await screen.findByText("Fresh cake");
  expect((await link()).value).toBe("");
  await userEvent.click(await button("Share file"));
  await vi.waitFor(() => expect(share).toHaveBeenCalledTimes(2));
  const files = share.mock.calls.map(([data]) => data.files?.[0]?.text());
  expect(await Promise.all(files)).toEqual(["bread", "cake"]);
});

test("a file that is not in the draft any more keeps its type", async () => {
  const share = shareSheet(({ files = [] }) => files.every(({ type }) => type === "image/png"));
  const { post, channel } = await waiting(LINKEDIN, {
    content: { segments: [text("Fresh bread", await image())], settings: {} },
  });
  const segments = [{ id: newId(), text: "Fresh bread", media_ids: [] }];
  const changed = { segments, copies: [], deleted_at: null, ...NO_CHANNELS, channels: [channel] };
  await receive("post", changed, post);
  open(post);
  const link = await screen.findByRole<HTMLAnchorElement>("link", { name: "Download image 1" });
  expect(link.download).toBe("piggy-1.png");
  await userEvent.click(await button("Share file"));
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
