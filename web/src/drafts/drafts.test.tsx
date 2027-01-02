import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { App } from "../App";
import { channelLike, receive as receiveRow } from "../publish/testing";
import { formatAgo } from "../publish/time";
import { SyncStatus } from "../SyncStatus";
import {
  type Copy,
  db,
  type Failure,
  NO_CHANNELS,
  type Post,
  type Row,
  rowsOf,
  type Segment,
  view,
} from "../sync/db";
import { newId } from "../sync/ids";
import { inOrder, savePost } from "../sync/mutations";
import { finishPull, finishPush, takeBatch } from "../sync/outbox";
import { mediaOf } from "../sync/segments";
import {
  closeBrowser,
  fetchMock,
  openBrowser,
  rememberSignedIn,
  session,
  storedImage,
} from "../testing";

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
});
afterEach(closeBrowser);

const segment = (text: string): Segment => ({ id: newId(), text, media_ids: [] });

async function posts() {
  const rows = (await rowsOf(db, "post").toArray()) as Row<"post">[];
  return rows.map(view);
}

/** Checks the texts of the only post, as they are stored. */
function expectStored(...texts: string[]) {
  return vi.waitFor(async () =>
    expect((await posts()).map((post) => post?.segments.map(({ text }) => text))).toEqual([texts]),
  );
}

async function openDraft(...segments: Segment[]) {
  const id = newId();
  await savePost(db, id, [], segments);
  history.replaceState(null, "", `/drafts/${id}`);
  render(<App />);
  const heading = await screen.findByRole("heading", { level: 1, name: "Draft" });
  // Otherwise it could take the focus away from a field later.
  await vi.waitFor(() => expect(document.activeElement).toBe(heading));
  // The page listens to dropped files a moment later.
  await act(async () => {});
  return id;
}

/** A version of the post that comes from the server. */
async function receive(id: string, post: Partial<Post>) {
  await db.outbox.clear();
  const data = { ...NO_CHANNELS, segments: [], copies: [], deleted_at: null, ...post };
  await finishPull(db, { since: 0 }, { rows: [{ entity: "post", id, seq: 1, data }], seq: 0 });
}

/** Only the newest change of a draft offers one, so there is never a choice. */
async function undo() {
  const button = await vi.waitFor(() => {
    const button = screen.getByRole<HTMLButtonElement>("button", { name: "Undo" });
    // The one before it can still be on its way.
    expect(button.disabled).toBe(false);
    return button;
  });
  await userEvent.click(button);
}

const noticeTexts = () =>
  [...document.querySelectorAll(".notice")].map(({ textContent }) => textContent);

/** Like a device that is slow: nothing is stored before the call of the function that this returns. */
function pause() {
  let release = () => {};
  const gate = new Promise<void>((resolve) => (release = resolve));
  inOrder(() => gate);
  // Otherwise the next test could not store anything if this one fails.
  onTestFinished(release);
  return release;
}

test("a new draft is stored while it is written, and an empty one is not", async () => {
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: "New draft" }));
  const text = await screen.findByRole("textbox", { name: "Text" });
  await vi.waitFor(() => expect(document.activeElement).toBe(text));
  expect(await db.rows.count()).toBe(0);

  await userEvent.type(text, "Hello");
  await expectStored("Hello");
  await userEvent.click(screen.getByRole("link", { name: "Drafts" }));
  expect((await screen.findByRole("link", { name: /^Hello/ })).textContent).toContain(
    "Not on the server yet",
  );
});

test("lists the draft that was edited last first, and says when that was", async () => {
  const hour = 3_600;
  const now = Math.floor(Date.now() / 1000);
  for (const [text, created, edited] of [
    ["Yesterday", 1, 30],
    ["Hours", 50, 2],
    ["Minutes", 40, 0.1],
    // From before Piggy kept the time.
    ["Old", 1_000, null],
  ] as const) {
    const id = newId((now - created * hour) * 1000);
    const edited_at = edited && now - edited * hour;
    await receive(id, { segments: [segment(text), segment("")], edited_at });
  }
  render(<App />);
  const items = () => screen.getAllByRole("listitem").map((item) => item.textContent);
  await screen.findByText("Hours");
  const date = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" });
  expect(items()).toEqual([
    "MinutesEdited 6 min ago · 2 posts",
    "HoursEdited 2 h ago · 2 posts",
    `YesterdayEdited ${date.format((now - 30 * hour) * 1000)} · 2 posts`,
    `OldEdited ${date.format((now - 1_000 * hour) * 1000)} · 2 posts`,
  ]);

  await userEvent.click(screen.getByText("Yesterday"));
  const [text] = await screen.findAllByRole("textbox", { name: "Text of post 1" });
  await userEvent.type(text as HTMLElement, "!");
  await userEvent.click(screen.getByRole("link", { name: "Drafts" }));
  await screen.findByText("Yesterday!");
  expect(items()[0]).toMatch(/^Yesterday!Edited just now · 2 posts/);
});

test.each([
  [-300, "just now"],
  [59, "just now"],
  [60, "1 min ago"],
  [3_599, "59 min ago"],
  [3_600, "1 h ago"],
  [86_399, "23 h ago"],
])("%s seconds ago is “%s”, whatever day it is", (seconds, text) => {
  const midnight = new Date(2026, 2, 10).getTime() / 1000;
  expect(formatAgo(midnight - seconds, midnight)).toBe(text);
  expect(formatAgo(midnight - 86_400, midnight)).toMatch(/2026/);
});

test("going back to the list leads to the old place, and a new visit to the top", async () => {
  await savePost(db, newId(), [], [segment("Far down")]);
  const scrollTo = vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  const focus = vi.spyOn(HTMLElement.prototype, "focus");
  render(<App />);
  const draft = await screen.findByText("Far down");
  expect(scrollTo).not.toHaveBeenCalled();
  expect(focus).toHaveBeenLastCalledWith({ preventScroll: false });
  vi.stubGlobal("scrollY", 700);
  await userEvent.click(draft);
  await screen.findByRole("heading", { level: 1, name: "Draft" });
  history.back();
  await screen.findByRole("heading", { level: 1, name: "Drafts" });
  await screen.findByText("Far down");
  expect(scrollTo.mock.calls).toEqual([[0, 700]]);
  // The one that was opened, and not the heading far above. If an edit moved it, the browser scrolls to it.
  expect(focus.mock.calls.slice(-2)).toEqual([[{ preventScroll: true }], []]);
  expect(document.activeElement?.textContent).toMatch(/^Far down/);

  await userEvent.click(screen.getByRole("link", { name: "Settings" }));
  await userEvent.click(screen.getByRole("link", { name: "Drafts" }));
  await screen.findByText("Far down");
  expect(scrollTo).toHaveBeenCalledTimes(1);
  expect(focus).toHaveBeenLastCalledWith({ preventScroll: false });
});

test("a list that was unloaded in the background opens at the old place", async () => {
  await savePost(db, newId(), [], [segment("Far down")]);
  const scrollTo = vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  const { unmount } = render(<App />);
  await screen.findByText("Far down");
  vi.stubGlobal("scrollY", 700);
  document.dispatchEvent(new Event("visibilitychange"));
  // A phone unloads it without a word.
  const stored = { ...sessionStorage };
  unmount();
  sessionStorage.clear();
  Object.assign(sessionStorage, stored);
  render(<App />);
  await screen.findByText("Far down");
  expect(scrollTo.mock.calls).toEqual([[0, 700]]);
});

test("a list that is opened by its address starts at the top, and keeps its own place", async () => {
  await savePost(db, newId(), [], [segment("Far down")]);
  const scrollTo = vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  /** Loads the web app like a browser does, and leaves the page at `y`. */
  const visit = async (y: number) => {
    vi.resetModules();
    await import("../PageHeading");
    const { unmount } = render(<App />);
    await screen.findByText("Far down");
    vi.stubGlobal("scrollY", y);
    unmount();
  };
  history.replaceState(null, "", "/drafts");
  await visit(700);
  history.pushState(null, "", "/drafts?other");
  await visit(300);
  expect(scrollTo).not.toHaveBeenCalled();
  history.back();
  await vi.waitFor(() => expect(location.search).toBe(""));
  await visit(700);
  expect(scrollTo.mock.calls).toEqual([[0, 700]]);
});

test("a text starts at the side where its script starts", async () => {
  await openDraft(segment("مرحبا"));
  expect(screen.getByRole("textbox", { name: "Text" }).dir).toBe("auto");
  await userEvent.click(screen.getByRole("link", { name: "Drafts" }));
  expect((await screen.findByText("مرحبا", { selector: ".preview" })).dir).toBe("auto");
});

test("the empty list says what it takes to publish", async () => {
  render(<App />);
  await screen.findByText("No drafts yet");
  const main = within(screen.getByRole("main"));
  const hint = main.getByText(/^You can write now\. To publish, add an account in the/);
  expect(within(hint).getByRole("link").getAttribute("href")).toBe("/settings");

  const channel = await act(() => receiveRow("channel", channelLike({})));
  await screen.findByText("Posts you are working on will be listed here.");
  expect(screen.queryByText(/^You can write now/)).toBeNull();
  await act(() => receiveRow("channel", channelLike({ state: "gone" }), channel));
  await screen.findByText(/^You can write now/);
});

test("nothing is called empty before everything has arrived, and writing works", async () => {
  await db.meta.clear();
  render(<App />);
  const main = within(await screen.findByRole("main"));
  const open = (name: string) => userEvent.click(screen.getByRole("link", { name }));
  const missing = () => main.findByText("Piggy has not loaded everything from the server yet.");
  await missing();
  expect(screen.queryByText("No drafts yet")).toBeNull();

  await userEvent.click(screen.getByRole("button", { name: "New draft" }));
  await userEvent.type(await screen.findByRole("textbox", { name: "Text" }), "Hello");
  await missing();
  expect(screen.queryByText(/add an account/)).toBeNull();
  await expectStored("Hello");
  await open("Drafts");
  await screen.findByRole("link", { name: /^Hello/ });

  for (const [name, empty] of [
    ["Scheduled", "Nothing scheduled"],
    ["Published", "Nothing published yet"],
  ] as const) {
    await open(name);
    await screen.findByRole("heading", { level: 1, name });
    await missing();
    expect(screen.queryByText(empty)).toBeNull();
  }
  await act(() => finishPull(db, { since: 0 }, { rows: [], seq: 0 }));
  await screen.findByText("Nothing published yet");
  await open("Scheduled");
  await screen.findByText("Nothing scheduled");
});

test("deletes a draft and brings it back", async () => {
  await savePost(db, newId(), [], [segment("Hello")]);
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: "Delete draft: Hello" }));
  await screen.findByText("No drafts yet");
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  await screen.findByRole("link", { name: /^Hello/ });
});

test("an undo does not lead away from the old place in the list", async () => {
  await savePost(db, newId(), [], [segment("One")]);
  await savePost(db, newId(), [], [segment("Two")]);
  vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: "Delete draft: One" }));
  const other = () => screen.findByRole("link", { name: /^Two/ });
  await userEvent.click(await other());
  await screen.findByRole("heading", { level: 1, name: "Draft" });
  history.back();
  await vi.waitFor(async () => expect(document.activeElement).toBe(await other()));
  const focus = vi.spyOn(HTMLElement.prototype, "focus");
  await undo();
  expect(document.activeElement).toBe(screen.getByRole("heading", { level: 1 }));
  expect(focus).toHaveBeenLastCalledWith({ preventScroll: true });
  await screen.findByRole("link", { name: /^One/ });
});

test("each of several deleted drafts can be brought back", async () => {
  // The one that is written last is the first in the list.
  for (const [index, text] of ["Three", "Two", "One"].entries()) {
    await savePost(db, newId(Date.now() + index * 1000), [], [segment(text)]);
  }
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: "Delete draft: Two" }));
  // Not at the top of the page, where the focus goes when its element is removed.
  expect(document.activeElement).toBe(screen.getByRole("link", { name: /^Three/ }));
  await vi.waitFor(() => expect(screen.queryByRole("link", { name: /^Two/ })).toBeNull());
  await userEvent.click(screen.getByRole("button", { name: "Delete draft: Three" }));
  expect(document.activeElement).toBe(screen.getByRole("link", { name: /^One/ }));
  await vi.waitFor(() => expect(screen.queryByRole("link", { name: /^Three/ })).toBeNull());
  await userEvent.click(screen.getByRole("button", { name: "Delete draft: One" }));
  await screen.findByText("No drafts yet");
  const undo = (text: string) =>
    within(screen.getByText(`Draft deleted: ${text}`).closest("li") as HTMLElement).getByRole(
      "button",
      { name: "Undo" },
    );
  await userEvent.click(undo("Two"));
  await userEvent.click(undo("One"));
  await screen.findByRole("link", { name: /^One/ });
  expect(screen.getAllByRole("link", { name: /^(One|Two|Three)/ })).toHaveLength(2);
  expect(screen.getByText("Draft deleted: Three")).toBeTruthy();
});

test.each([
  ["leaves it", (undo: Element) => fireEvent.pointerOut(undo)],
  // The browsers leave out the first event if something under the pointer went away.
  ["is somewhere else", () => fireEvent.pointerOver(screen.getByRole("heading", { level: 1 }))],
])("an undo stays for as long as it has the focus, and until the pointer %s", async (_, leave) => {
  await savePost(db, newId(), [], [segment("Hello")]);
  render(<App />);
  const remove = await screen.findByRole("button", { name: "Delete draft: Hello" });
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"], shouldAdvanceTime: true });
  try {
    fireEvent.click(remove);
    const undo = await screen.findByRole("button", { name: "Undo" });
    const pass = (seconds: number) => act(() => vi.advanceTimersByTimeAsync(seconds * 1000));
    act(() => undo.focus());
    await pass(60);
    expect(undo.isConnected).toBe(true);
    // The server has to keep the files for as long.
    const until = (await db.meta.get("undo-until"))?.value;
    expect(until).toBeGreaterThan(Date.now());

    fireEvent.pointerOver(undo);
    act(() => undo.blur());
    await pass(60);
    expect(undo.isConnected).toBe(true);
    leave(undo);
    await pass(9);
    expect(undo.isConnected).toBe(true);
    await pass(2);
    expect(undo.isConnected).toBe(false);
  } finally {
    vi.useRealTimers();
  }
});

test("an undo that did not work can be tried again", async () => {
  await savePost(db, newId(), [], [segment("Hello")]);
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: "Delete draft: Hello" }));
  await screen.findByText("No drafts yet");
  vi.spyOn(db.outbox, "add").mockRejectedValueOnce(new Error("Out of space"));
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  await screen.findByText(/^That did not work.*Out of space/);
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  await screen.findByRole("link", { name: /^Hello/ });
});

test("an undo is over before an older one can start, also if it does not work", async () => {
  await openDraft(segment("One"), segment("Two"), segment("Three"));
  await userEvent.click(await screen.findByRole("button", { name: "Remove post 1" }));
  await userEvent.click(screen.getByRole("button", { name: "Remove post 1" }));
  await expectStored("Three");
  const release = pause();
  vi.spyOn(db.rows, "put").mockRejectedValueOnce(new Error("Out of space"));
  await undo();
  const removed = "Post 1 removed from the thread";
  expect(noticeTexts()).toEqual([removed, `${removed}Undo`]);
  // So a second tap does nothing.
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "Undo" }).disabled).toBe(true);
  release();
  await screen.findByText(/^That did not work/);
  expect(noticeTexts()).toEqual([removed, "That did not work. Error: Out of spaceUndo"]);
  await undo();
  await expectStored("Two", "Three");
  await undo();
  await expectStored("One", "Two", "Three");
});

test("the removal of a blank post can be undone before an older change", async () => {
  await openDraft(segment("One"), segment("Two"), segment(""));
  await userEvent.click(await screen.findByRole("button", { name: "Remove post 1" }));
  await userEvent.click(screen.getByRole("button", { name: "Remove post 2" }));
  await expectStored("Two");
  await undo();
  await expectStored("Two", "");
  await undo();
  await expectStored("One", "Two", "");
});

test("a deletion can be undone before an older change, also while it is not stored yet", async () => {
  await openDraft(segment("One"), segment("Two"));
  await userEvent.click(await screen.findByRole("button", { name: "Remove post 1" }));
  await expectStored("Two");
  const release = pause();
  fireEvent.click(screen.getByRole("button", { name: "Delete" }));
  expect(noticeTexts()).toEqual([
    "Post 1 removed from the thread",
    expect.stringMatching(/^Draft deleted.*Undo$/),
  ]);
  await undo();
  release();
  await vi.waitFor(() => expect(noticeTexts()).toEqual(["Post 1 removed from the threadUndo"]));
  expect(await posts()).toMatchObject([{ deleted_at: null, segments: [{ text: "Two" }] }]);
  await undo();
  await expectStored("One", "Two");
});

test("a draft that is deleted again after an undo stays deleted, also on a slow device", async () => {
  await savePost(db, newId(), [], [segment("Hello")]);
  render(<App />);
  const remove = await screen.findByRole("button", { name: "Delete draft: Hello" });
  const release = pause();
  fireEvent.click(remove);
  await undo();
  fireEvent.click(remove);
  release();
  await screen.findByText("No drafts yet");
  await vi.waitFor(() => expect(noticeTexts()).toEqual(["Draft deleted: HelloUndo"]));
  expect(await posts()).toMatchObject([{ deleted_at: expect.any(Number) }]);
});

test("says so if a draft could not be deleted", async () => {
  await savePost(db, newId(), [], [segment("Hello")]);
  render(<App />);
  const remove = await screen.findByRole("button", { name: "Delete draft: Hello" });
  vi.spyOn(db.rows, "put").mockRejectedValueOnce(new Error("Out of space"));
  await userEvent.click(remove);
  await screen.findByText("The draft was not deleted. Error: Out of space");
  // There is nothing to undo.
  expect(noticeTexts()).toHaveLength(1);
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  screen.getByRole("link", { name: /^Hello/ });
});

test("a notice does not stay because of a button that went away with the focus", async () => {
  await savePost(db, newId(), [], [segment("Hello")]);
  render(<App />);
  const remove = await screen.findByRole("button", { name: "Delete draft: Hello" });
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"], shouldAdvanceTime: true });
  try {
    const release = pause();
    vi.spyOn(db.rows, "put").mockRejectedValueOnce(new Error("Out of space"));
    fireEvent.click(remove);
    act(() => screen.getByRole("button", { name: "Undo" }).focus());
    release();
    await screen.findByText(/^The draft was not deleted/);
    // The time starts now.
    await act(async () => {});
    await act(() => vi.advanceTimersByTimeAsync(11_000));
    expect(noticeTexts()).toEqual([]);
  } finally {
    vi.useRealTimers();
  }
});

test("an older undo gets its whole time when it is offered again", async () => {
  await openDraft(segment("One"), segment("Two"), segment("Three"));
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"], shouldAdvanceTime: true });
  try {
    const remove = async () =>
      fireEvent.click(await screen.findByRole("button", { name: "Remove post 1" }));
    const pass = (seconds: number) => act(() => vi.advanceTimersByTimeAsync(seconds * 1000));
    await remove();
    await pass(5);
    await remove();
    await pass(9);
    await db.meta.delete("undo-until");
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await expectStored("Two", "Three");
    await vi.waitFor(() => expect(noticeTexts()).toHaveLength(1));
    // The server has to keep the files for as long.
    await vi.waitFor(async () =>
      expect((await db.meta.get("undo-until"))?.value).toBeGreaterThan(Date.now()),
    );
    await pass(9);
    expect(noticeTexts()).toEqual(["Post 1 removed from the threadUndo"]);
    await pass(2);
    expect(noticeTexts()).toEqual([]);
  } finally {
    vi.useRealTimers();
  }
});

test("the newest notice is in view, unless the user is busy with an older one", async () => {
  // The one that is written last is the first in the list.
  for (const [index, text] of ["Three", "Two", "One"].entries()) {
    await savePost(db, newId(Date.now() + index * 1000), [], [segment(text)]);
  }
  render(<App />);
  const remove = async (text: string) => {
    await userEvent.click(await screen.findByRole("button", { name: `Delete draft: ${text}` }));
    return (await screen.findByText(`Draft deleted: ${text}`)).closest("ul") as HTMLElement;
  };
  const list = await remove("One");
  // jsdom does not know how high anything is.
  Object.defineProperty(list, "scrollHeight", { get: () => 100 * list.children.length });
  await remove("Two");
  await vi.waitFor(() => expect(list.scrollTop).toBe(200));
  list.scrollTop = 0;
  fireEvent.pointerOver(within(list).getByText("Draft deleted: One"));
  fireEvent.click(screen.getByRole("button", { name: "Delete draft: Three" }));
  await screen.findByText("Draft deleted: Three");
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(list.scrollTop).toBe(0);
});

test("a notice does not cover what has the focus", async () => {
  await savePost(db, newId(), [], [segment("One")]);
  await savePost(db, newId(), [], [segment("Two")]);
  // jsdom does not know how high anything is.
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(70);
  const room = () => document.documentElement.style.getPropertyValue("--notices");
  render(<App />);
  const remove = await screen.findByRole("button", { name: "Delete draft: One" });
  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  await userEvent.click(remove);
  await vi.waitFor(() =>
    expect(scroll.mock.contexts).toContain(screen.getByRole("link", { name: /^Two/ })),
  );
  expect(room()).toBe("70px");
  await undo();
  await vi.waitFor(() => expect(noticeTexts()).toEqual([]));
  expect(room()).toBe("");
});

test("the page of a deleted draft offers to restore it", async () => {
  await openDraft(segment("Hello"));
  const address = location.pathname;
  await userEvent.click(await screen.findByRole("button", { name: "Delete" }));
  await screen.findByText("No drafts yet");
  history.back();
  await vi.waitFor(() => expect(location.pathname).toBe(address));
  await userEvent.click(await screen.findByRole("button", { name: "Restore" }));
  await screen.findByDisplayValue("Hello");
});

test("a draft without text is called after what is attached to it", async () => {
  const image = await receiveRow("media", storedImage());
  const other = await receiveRow("media", storedImage("A cow"));
  const own = { segments: [segment("For LinkedIn")], settings: {}, reminder: null };
  const linkedin = await receiveRow("channel", channelLike({ platform: "linkedin" }));
  const base = { copies: [], deleted_at: null, ...NO_CHANNELS };
  const withImages = (...ids: string[]) => [{ ...segment(""), media_ids: ids }];
  for (const post of [
    { segments: withImages(image) },
    { segments: withImages(other, image) },
    { segments: [segment("")], channels: [linkedin], variants: { [linkedin]: own } },
  ]) {
    await receiveRow("post", { ...base, ...post });
  }
  const asked = vi.spyOn(db.rows, "bulkGet");
  render(<App />);
  await screen.findByRole("link", { name: /^For LinkedIn/ });
  screen.getByRole("link", { name: /^2 images: A cow/ });
  // However many drafts there are.
  expect(asked).toHaveBeenCalledTimes(1);
  // The AI writes an alt text while the page is open.
  await act(() => receiveRow("media", storedImage("The red barn", "ai"), image));
  await userEvent.click(await screen.findByRole("link", { name: /^Image: The red barn/ }));
  await userEvent.click(await screen.findByRole("button", { name: "Delete" }));
  await screen.findByText("Draft deleted: Image: The red barn");
  await vi.waitFor(() =>
    expect(screen.getAllByRole("button", { name: /^Delete/ })).toHaveLength(2),
  );
  history.back();
  await screen.findByText("This draft was deleted");
  await screen.findByText("Image: The red barn");
});

test("writes a thread: adds, moves and removes posts", async () => {
  await openDraft(segment("One"));
  await userEvent.click(screen.getByRole("button", { name: "Add to thread" }));
  expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Text of post 2" }));
  await userEvent.keyboard("Two");
  await expectStored("One", "Two");

  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  await userEvent.click(screen.getByRole("button", { name: "Move post 2 up" }));
  await expectStored("Two", "One");
  // The first post cannot go up any further, so the focus goes to the other arrow.
  const down = screen.getByRole("button", { name: "Move post 1 down" });
  expect(document.activeElement).toBe(down);
  // The post can be somewhere else on the page now.
  expect(scroll.mock.contexts).toContain(down);

  await userEvent.click(screen.getByRole("button", { name: "Remove post 1" }));
  await expectStored("One");
  const rest = screen.getByRole("region", { name: "Post" });
  expect(document.activeElement).toBe(rest);
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  expect(document.activeElement).toBe(rest);
  await expectStored("Two", "One");
});

test("adds a post in the middle of a thread", async () => {
  await openDraft(segment("One"), segment("Two"));
  // Below the last one is the button for that.
  expect(screen.queryByRole("button", { name: "Add a post below post 2" })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Add a post below post 1" }));
  expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Text of post 2" }));
  await userEvent.keyboard("New");
  await expectStored("One", "New", "Two");
});

test("shows a change from another device and keeps the cursor in place", async () => {
  const one = segment("Hello world");
  const id = await openDraft(one);
  const field = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Text" });
  field.focus();
  field.setSelectionRange(5, 5);
  await receive(id, { segments: [{ ...one, text: "Hello big world" }] });
  await vi.waitFor(() => expect(field.value).toBe("Hello big world"));
  expect(field.selectionStart).toBe(5);

  field.setSelectionRange(15, 15);
  await userEvent.keyboard("!");
  await expectStored("Hello big world!");
});

test("shows the text that lost, and can put it back", async () => {
  const one = segment("Theirs");
  const copies: Copy[] = [{ id: newId(), of: one.id, text: "Mine" }];
  const id = await openDraft(one);
  await receive(id, { segments: [one], copies });
  const notice = within(await screen.findByRole("complementary", { name: "Other version" }));
  notice.getByText("Mine");
  // The other side can be an AI agent, which is no device.
  notice.getByText("This text was changed in two places.");
  await userEvent.click(notice.getByRole("button", { name: "Use this version" }));
  await expectStored("Mine");
  await vi.waitFor(() => expect(screen.queryByRole("complementary")).toBeNull());
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "Post" }));
});

/** The draft with the text "Theirs" and the copy "Mine". */
async function openConflict() {
  const one = segment("Theirs");
  const id = await openDraft(one);
  const copies = [{ id: newId(), of: one.id, text: "Mine" }];
  await receive(id, { segments: [one], copies });
  return userEvent.click(await screen.findByRole("button", { name: "Use this version" }));
}

const copyTexts = async () => (await posts())[0]?.copies.map(({ text }) => text);

test.each([
  ["nothing", "Mine", ["Mine"]],
  ["more", "Mine and more", ["Mine", "Mine and more"]],
  ["something else", "x", ["Mine", "x"]],
  ["no text any more", "", ["Mine"]],
  ["the old text", "Theirs", ["Mine"]],
])(
  "an undo brings back both versions if there is %s in the text since",
  async (_, text, copies) => {
    await openConflict();
    fireEvent.change(await screen.findByDisplayValue("Mine"), { target: { value: text } });
    await expectStored(text);
    await undo();
    await expectStored("Theirs");
    expect(await copyTexts()).toEqual(copies);
    await screen.findAllByRole("complementary", { name: "Other version" });
    // In the same change, the server would drop the copy that comes back.
    const changes = (await db.outbox.toArray()).map(({ change }) => change);
    expect(changes).toMatchObject([
      { drop_copies: [expect.any(String)], add_copies: [] },
      { drop_copies: [], add_copies: copies.map((text) => ({ text })) },
    ]);
  },
);

/** The same in a thread, where the user takes the copy. */
async function useCopyInThread() {
  const [one, two] = [segment("Theirs"), segment("Two")];
  const id = await openDraft(one, two);
  const copies = [{ id: newId(), of: one.id, text: "Mine" }];
  await receive(id, { segments: [one, two], copies });
  await userEvent.click(await screen.findByRole("button", { name: "Use this version" }));
  await expectStored("Mine", "Two");
  return { id, two };
}

test.each(["Mine", ""])(
  "the text that a copy replaced comes back even if its post was removed after it, with the text %j",
  async (text) => {
    await useCopyInThread();
    fireEvent.change(screen.getByDisplayValue("Mine"), { target: { value: text } });
    await userEvent.click(screen.getByRole("button", { name: "Remove post 1" }));
    await expectStored("Two");
    await undo();
    await expectStored(text, "Two");
    await undo();
    await expectStored("Theirs", "Two");
    expect(await copyTexts()).toEqual(["Mine"]);
  },
);

test("the text that a copy replaced comes back as one if another device removed its post", async () => {
  const { id, two } = await useCopyInThread();
  await receive(id, { segments: [two] });
  await undo();
  await vi.waitFor(async () => expect(await copyTexts()).toEqual(["Mine", "Theirs"]));
  await expectStored("Two");
});

test.each(["after", "before"])(
  "an undo %s the storage has answered takes out the post that a copy was added as",
  async (when) => {
    const one = segment("Theirs");
    const id = await openDraft(one);
    await receive(id, { segments: [one], copies: [{ id: newId(), of: newId(), text: "Mine" }] });
    const use = await screen.findByRole("button", { name: "Use this version" });
    const release = pause();
    await userEvent.click(use);
    expect(document.activeElement).toBe(screen.getByRole("region", { name: "Post 2 of 2" }));
    if (when === "after") {
      release();
      await expectStored("Theirs", "Mine");
      await vi.waitFor(() => expect(use.isConnected).toBe(false));
    }
    await undo();
    release();
    await vi.waitFor(() => expect(noticeTexts()).toEqual([]));
    await expectStored("Theirs");
    expect(await copyTexts()).toEqual(["Mine"]);
    await screen.findByRole("region", { name: "Post" });
    expect(use.isConnected).toBe(false);
    expect(document.activeElement).toBe(screen.getByRole("heading", { level: 1 }));
  },
);

test("an undo leaves a blank post if another device removed all others", async () => {
  const one = segment("Theirs");
  const id = await openDraft(one);
  await receive(id, { segments: [one], copies: [{ id: newId(), of: newId(), text: "Mine" }] });
  await userEvent.click(await screen.findByRole("button", { name: "Use this version" }));
  await expectStored("Theirs", "Mine");
  await receive(id, { segments: (await posts())[0]?.segments.slice(1) });
  await expectStored("Mine");
  await undo();
  await expectStored("");
  expect(await copyTexts()).toEqual(["Mine"]);
});

test("a copy that was discarded can be brought back", async () => {
  const one = segment("Theirs");
  const id = await openDraft(one);
  await receive(id, { segments: [one], copies: [{ id: newId(), of: one.id, text: "Mine" }] });
  await userEvent.click(await screen.findByRole("button", { name: "Discard" }));
  await vi.waitFor(async () => expect(await copyTexts()).toEqual([]));
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  await vi.waitFor(async () => expect(await copyTexts()).toEqual(["Mine"]));
  await expectStored("Theirs");
});

test("the lost text of a post that is gone can still be used", async () => {
  const one = segment("Theirs");
  const id = await openDraft(one);
  await receive(id, { segments: [one], copies: [{ id: newId(), of: newId(), text: "Mine" }] });
  await userEvent.click(await screen.findByRole("button", { name: "Use this version" }));
  await expectStored("Theirs", "Mine");
});

test("adds a pasted image with an alt text, and removes it", async () => {
  await openDraft(segment("Look"));
  const file = new File(["bytes"], "pig.png", { type: "image/png" });
  const text = screen.getByRole("textbox", { name: "Text" });
  fireEvent.paste(text, { clipboardData: { files: [file], types: ["Files"] } });
  await userEvent.type(await screen.findByLabelText("Alt text"), "A pig");
  await screen.findByRole("img", { name: "A pig" });
  expect((await db.blobs.toArray())[0]?.blob.size).toBe(5);
  screen.getByText("Waiting to be uploaded");

  await userEvent.click(screen.getByRole("button", { name: "Remove image" }));
  expect(screen.queryByRole("img", { name: "A pig" })).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "Post" }));
  await vi.waitFor(async () => expect((await posts())[0]?.segments[0]?.media_ids).toEqual([]));
});

test("a removed image comes back at its place and with its alt text", async () => {
  const media = [newId(), newId(), newId()];
  for (const id of media) {
    await db.blobs.put({ id, blob: new File(["bytes"], "pig.png", { type: "image/png" }) });
  }
  await openDraft({ ...segment("Look"), media_ids: media });
  // They do not all appear at once.
  await vi.waitFor(() => expect(screen.getAllByLabelText(/^Alt text/)).toHaveLength(3));
  await userEvent.type(screen.getAllByLabelText(/^Alt text/)[1] as HTMLElement, "A pig");
  const buttons = screen.getAllByRole("button", { name: /^Remove image/ });
  await userEvent.click(buttons[1] as HTMLElement);
  expect(document.activeElement).toBe(document.querySelector(`[data-media="${media[2]}"]`));
  const shown = async () => (await posts())[0]?.segments[0]?.media_ids;
  await vi.waitFor(async () => expect(await shown()).toEqual([media[0], media[2]]));
  // The file was not uploaded yet, so nobody else has it.
  await takeBatch(db, 100);
  expect(await db.blobs.get(media[1] as string)).toBeUndefined();

  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  await vi.waitFor(async () => expect(await shown()).toEqual(media));
  await screen.findByRole("img", { name: "A pig" });
});

/** The ids of images that this browser has. */
async function storedImages(count: number) {
  const images = Array.from({ length: count }, () => newId());
  const blob = new File(["bytes"], "pig.png", { type: "image/png" });
  await db.blobs.bulkPut(images.map((id) => ({ id, blob })));
  return images;
}

const shownImages = async () =>
  (await posts())[0]?.segments.flatMap(({ media_ids }) => media_ids) ?? [];

test("removed images come back in their old order", async () => {
  const images = await storedImages(3);
  await openDraft({ ...segment("Look"), media_ids: images });
  const remove = async () => {
    const left = screen.queryAllByRole("button", { name: /^Remove image/ }).length;
    await userEvent.click(screen.getAllByRole("button", { name: /^Remove image/ })[0] as Element);
    expect(screen.queryAllByRole("button", { name: /^Remove image/ })).toHaveLength(left - 1);
  };
  await vi.waitFor(() =>
    expect(screen.getAllByRole("button", { name: /^Remove image/ })).toHaveLength(3),
  );
  await remove();
  await remove();
  await undo();
  await vi.waitFor(async () => expect(await shownImages()).toEqual(images.slice(1)));
  await undo();
  // The first one is the cover.
  await vi.waitFor(async () => expect(await shownImages()).toEqual(images));
});

test("an image comes back even if its post was removed after it", async () => {
  const images = await storedImages(1);
  await openDraft(segment("One"), { ...segment("Two"), media_ids: images }, segment("Three"));
  await userEvent.click(await screen.findByRole("button", { name: "Remove image" }));
  await userEvent.click(screen.getByRole("button", { name: "Remove post 2" }));
  await undo();
  await undo();
  await expectStored("One", "Two", "Three");
  await vi.waitFor(async () => expect((await posts())[0]?.segments[1]?.media_ids).toEqual(images));
});

test("an image comes back at its place if another device removed its post", async () => {
  const images = await storedImages(1);
  const [one, two, three] = [segment("One"), segment("Two"), segment("Three")];
  const id = await openDraft(one, { ...two, media_ids: images }, three);
  await userEvent.click(await screen.findByRole("button", { name: "Remove image" }));
  await vi.waitFor(async () => expect(await shownImages()).toEqual([]));
  await receive(id, { segments: [one, three] });
  await expectStored("One", "Three");
  await undo();
  await expectStored("One", "", "Three");
  expect(await shownImages()).toEqual(images);
});

test("the undo for an image does not bring back a draft that was deleted after it", async () => {
  const images = await storedImages(1);
  await openDraft({ ...segment("Look"), media_ids: images });
  await userEvent.click(await screen.findByRole("button", { name: "Remove image" }));
  await userEvent.click(screen.getByRole("button", { name: "Delete" }));
  await screen.findByText(/^Draft deleted/);
  screen.getByText("Image removed");
  await undo();
  await vi.waitFor(async () => expect(await posts()).toMatchObject([{ deleted_at: null }]));
  expect(await shownImages()).toEqual([]);
  await undo();
  await vi.waitFor(async () => expect(await shownImages()).toEqual(images));
});

test("text copied from an office app is not pasted as an image", async () => {
  await openDraft(segment("Look"));
  const file = new File(["bytes"], "image.png", { type: "image/png" });
  const text = screen.getByRole("textbox", { name: "Text" });
  const wasHandled = !fireEvent.paste(text, {
    clipboardData: { files: [file], types: ["text/plain", "Files"], getData: () => "Hi" },
  });
  expect(wasHandled).toBe(false);
  expect(await db.blobs.count()).toBe(0);
});

test("says at once which files cannot be used, and adds the others", async () => {
  await openDraft(segment("Look"));
  const huge = new File(["x"], "holiday.mp4", { type: "video/mp4" });
  Object.defineProperty(huge, "size", { value: 2 ** 30 + 1 });
  const files = [
    new File(["x"], "scan.pdf", { type: "application/pdf" }),
    huge,
    new File(["x"], "pig.png", { type: "image/png" }),
  ];
  fireEvent.drop(screen.getByRole("textbox", { name: "Text" }), { dataTransfer: { files } });
  const alert = await screen.findByText(/cannot be used/);
  expect(alert.textContent).toMatch(/“scan.pdf” cannot be used.*“holiday.mp4” is too large/);
  await screen.findByLabelText("Alt text");
  expect(await db.blobs.count()).toBe(1);
});

test("says at the post which file cannot be used, until the user chooses another one", async () => {
  await openDraft(segment("One"), segment("Two"));
  const second = screen.getByRole("region", { name: "Post 2 of 2" });
  const choose = (name: string, type: string) =>
    fireEvent.change(second.querySelector("input[type=file]") as Element, {
      target: { files: [new File(["x"], name, { type })] },
    });
  choose("scan.pdf", "application/pdf");
  await within(second).findByText(/^“scan.pdf” cannot be used/);
  choose("pig.png", "image/png");
  await within(second).findByLabelText("Alt text");
  expect(screen.queryByText(/cannot be used/)).toBeNull();
});

test("catches a file that is dropped beside the text, and shows who gets it", async () => {
  await openDraft(segment("One"), segment("Two"));
  const first = screen.getByRole("region", { name: "Post 1 of 2" });
  const last = screen.getByRole("region", { name: "Post 2 of 2" });
  const heading = screen.getByRole("heading", { level: 1 });
  const files = [new File(["x"], "pig.png", { type: "image/png" })];
  const dataTransfer = { types: ["Files"], files };
  const targets = () => [...document.querySelectorAll(".drop-target")];

  fireEvent.dragOver(within(first).getByRole("textbox"), { dataTransfer });
  expect(targets()).toEqual([first]);
  fireEvent.dragLeave(first, { relatedTarget: null });
  expect(targets()).toEqual([]);
  // Words can still be moved from one text to another.
  expect(fireEvent.dragOver(first, { dataTransfer: { types: ["text/plain"], files: [] } })).toBe(
    true,
  );

  expect(fireEvent.dragOver(heading, { dataTransfer })).toBe(false);
  expect(targets()).toEqual([last]);
  // Otherwise the browser would open the file.
  expect(fireEvent.drop(heading, { dataTransfer })).toBe(false);
  expect(targets()).toEqual([]);
  await within(last).findByLabelText("Alt text");
});

test("images can be put into another order", async () => {
  const media = [newId(), newId(), newId()];
  for (const id of media) {
    await db.blobs.put({ id, blob: new File(["bytes"], "pig.png", { type: "image/png" }) });
  }
  await openDraft({ ...segment("Look"), media_ids: media });
  const [one, two, three] = media;
  const order = (...ids: (string | undefined)[]) =>
    vi.waitFor(async () => expect((await posts())[0]?.segments[0]?.media_ids).toEqual(ids));
  // Every image has its own names.
  await screen.findByRole("textbox", { name: "Alt text of image 3" });
  screen.getByRole("button", { name: "Remove image 3" });
  screen.getByText("Image 3");

  await userEvent.click(screen.getByRole("button", { name: "Move image 3 up" }));
  await order(one, three, two);
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Move image 2 up" }));
  await userEvent.click(screen.getByRole("button", { name: "Move image 2 up" }));
  await order(three, one, two);
  // It is the first one now, so the focus goes to the other arrow.
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Move image 1 down" }));
});

test("says that the end of a text was cut off when it was pasted", async () => {
  await openDraft(segment("Look "));
  const text = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Text" });
  text.focus();
  text.setSelectionRange(5, 5);
  await userEvent.paste("a".repeat(99_995));
  expect(text.value).toHaveLength(100_000);
  expect(screen.queryByText(/is missing/)).toBeNull();
  await userEvent.paste("b");
  screen.getByText("The end of what you pasted is missing: there is room for 100,000 characters.");
  fireEvent.change(text, { target: { value: "Look" } });
  expect(screen.queryByText(/is missing/)).toBeNull();
  // The user has read it by then.
  fireEvent.change(text, { target: { value: "a".repeat(100_000) } });
  expect(screen.queryByText(/is missing/)).toBeNull();
  fireEvent.change(text, { target: { value: "Look" } });
  await expectStored("Look");
});

test("says that the end is missing too if there was no room for a whole emoji", async () => {
  await openDraft(segment("x"));
  const text = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Text" });
  text.setSelectionRange(1, 1);
  const pasted = "🐷".repeat(50_000);
  fireEvent.paste(text, {
    clipboardData: { files: [], types: ["text/plain"], getData: () => pasted },
  });
  // This is what the browsers make of it.
  fireEvent.change(text, { target: { value: `x${pasted.slice(0, -2)}` } });
  screen.getByText(/^The end of what you pasted is missing/);
  fireEvent.change(text, { target: { value: "Look" } });
  await expectStored("Look");
});

test("says that a video is only on the server when it does not play", async () => {
  const media = newId();
  const data = { ...storedImage(), mime: "video/mp4" };
  await finishPull(
    db,
    { since: 0 },
    { rows: [{ entity: "media", id: media, seq: 1, data }], seq: 0 },
  );
  fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
  await openDraft({ ...segment("Look"), media_ids: [media] });
  const video = await vi.waitUntil(() => document.querySelector("video"));
  await screen.findByText(/^Offline/, { selector: ".sync-status" });
  fireEvent.error(video);
  screen.getByText(/^This video is only on the server/);
});

test("a file that the browser cannot store does not get into the draft", async () => {
  await openDraft(segment("Look"));
  vi.spyOn(db.blobs, "bulkPut").mockRejectedValueOnce(new Error("Private window"));
  const files = [new File(["x"], "pig.png", { type: "image/png" })];
  const text = screen.getByRole("textbox", { name: "Text" });
  fireEvent.drop(text, { dataTransfer: { files } });
  await screen.findByText(/^This browser cannot store files.*Private window/);

  await userEvent.type(text, " here");
  await expectStored("Look here");
  expect((await posts())[0]?.segments[0]?.media_ids).toEqual([]);
});

test("warns loudly when the browser cannot store a change, and stores it with the next one", async () => {
  const one = segment("a");
  const id = await openDraft(one);
  const put = vi.spyOn(db.rows, "put").mockRejectedValueOnce(new Error("Quota exceeded"));
  const text = screen.getByRole("textbox", { name: "Text" });
  await userEvent.type(text, "b");
  await screen.findByText(/^Your last change is not saved.*Quota exceeded/);
  put.mockRestore();
  // What only the screen has must not be replaced.
  await receive(id, { segments: [{ ...one, text: "a from elsewhere" }] });
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(text).toHaveProperty("value", "ab");
  expect(screen.queryByText("Saved on the server")).toBeNull();

  await userEvent.type(text, "c");
  await expectStored("abc");
  await vi.waitFor(() => expect(screen.queryByText(/^Your last change is not saved/)).toBeNull());
});

test("says that changes are lost once their page is closed, until the user knows it", async () => {
  await openDraft(segment("a"));
  const put = vi.spyOn(db.rows, "put").mockRejectedValue(new Error("Quota exceeded"));
  const change = (value: string) =>
    fireEvent.change(screen.getByRole("textbox", { name: "Text" }), { target: { value } });
  const leave = () => userEvent.click(screen.getByRole("link", { name: "Drafts" }));
  change("ab");
  await screen.findByText(/^Your last change is not saved/);
  await leave();
  await screen.findByRole("heading", { name: "1 change was not saved" });

  // The other one only fails when its page is closed.
  await userEvent.click(await screen.findByRole("link", { name: /^a/ }));
  await screen.findByDisplayValue("a");
  const release = pause();
  change("abc");
  await leave();
  release();
  await screen.findByRole("heading", { name: "2 changes were not saved" });

  // A change that is stored, but not sent yet, says nothing about them.
  put.mockRestore();
  await userEvent.click(await screen.findByRole("button", { name: "New draft" }));
  await userEvent.type(await screen.findByRole("textbox", { name: "Text" }), "b");
  await vi.waitFor(async () => expect(await db.rows.count()).toBe(2));
  screen.getByText(/^2 changes were not saved\. The top/);
  await userEvent.click(screen.getByRole("button", { name: "Dismiss" }));
  await vi.waitFor(() => expect(screen.queryByText(/Quota exceeded/)).toBeNull());
  expect(document.activeElement).toBe(screen.getByRole("heading", { level: 1 }));
});

test("a change that could not be stored is part of the next one, even if that was typed already", async () => {
  const one = segment("Hello");
  const id = await openDraft(one);
  await receive(id, { segments: [one] });
  const text = await screen.findByDisplayValue("Hello");
  vi.spyOn(db.rows, "put").mockImplementationOnce(() => {
    fireEvent.change(text, { target: { value: "Hello big world" } });
    throw new Error("Quota exceeded");
  });
  fireEvent.change(text, { target: { value: "Hello big" } });
  await expectStored("Hello big world");
  // With "Hello big" as the base, the server would not get to know that "big" is new.
  expect(await db.outbox.toArray()).toMatchObject([{ change: { base: [one] } }]);
});

test("what is typed after another change is stored after it", async () => {
  await openDraft(segment("Hello"));
  const text = screen.getByDisplayValue("Hello");
  let release = () => {};
  const gate = new Promise<void>((resolve) => (release = resolve));
  inOrder(() => gate);
  fireEvent.change(text, { target: { value: "Hello you" } });
  // Like a tap on "Publish", which must not send words that came later.
  const seen = inOrder(async () => (await posts())[0]?.segments[0]?.text);
  fireEvent.change(text, { target: { value: "Hello you two" } });
  release();
  expect(await seen).toBe("Hello you");
  await expectStored("Hello you two");
});

test("keys that come faster than they can be stored are stored together", async () => {
  await openDraft(segment("Hello"));
  const text = screen.getByDisplayValue("Hello");
  let release = () => {};
  const gate = new Promise<void>((resolve) => (release = resolve));
  inOrder(() => gate);
  const put = vi.spyOn(db.rows, "put");
  for (const value of ["Hello y", "Hello yo", "Hello you"]) {
    fireEvent.change(text, { target: { value } });
  }
  release();
  await expectStored("Hello you");
  expect(put).toHaveBeenCalledOnce();
});

test("a copy that is used right after a key is pressed is gone", async () => {
  const one = segment("Theirs");
  const id = await openDraft(one);
  await receive(id, { segments: [one], copies: [{ id: newId(), of: one.id, text: "Mine" }] });
  const use = await screen.findByRole("button", { name: "Use this version" });
  const release = pause();
  fireEvent.change(screen.getByDisplayValue("Theirs"), { target: { value: "Theirs!" } });
  fireEvent.click(use);
  release();
  await expectStored("Mine");
  expect(await copyTexts()).toEqual([]);
});

/** jsdom has no `execCommand`. This one does what the browsers do, and notes the texts. */
function stubTyping() {
  const typed: string[] = [];
  const execCommand = (_: string, _ui: boolean, text: string) => {
    const field = document.activeElement as HTMLTextAreaElement;
    typed.push(text);
    field.setRangeText(text, field.selectionStart, field.selectionEnd, "end");
    fireEvent.input(field);
  };
  Object.assign(document, { execCommand });
  onTestFinished(() => void Reflect.deleteProperty(document, "execCommand"));
  return typed;
}

test("a change from elsewhere is typed into the field that has the focus, also in the middle of a word", async () => {
  const typed = stubTyping();
  const one = segment("Hello");
  const id = await openDraft(one);
  const field = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Text" });
  field.focus();
  // It must not wait: what is published is what is stored, and the user has to see it.
  fireEvent.compositionStart(field);
  await receive(id, { segments: [{ ...one, text: "Hello world" }] });
  await vi.waitFor(() => expect(field.value).toBe("Hello world"));
  expect(field.isConnected).toBe(true);
  expect(typed).toEqual([" world"]);
  // Nobody wrote it here.
  expect(await db.outbox.count()).toBe(0);
});

test("a field that does not have the focus is a new one after a change from elsewhere", async () => {
  const typed = stubTyping();
  const one = segment("Hello");
  const id = await openDraft(one);
  const field = screen.getByDisplayValue("Hello");
  await receive(id, { segments: [{ ...one, text: "Hello world" }] });
  await screen.findByDisplayValue("Hello world");
  // What the browser would undo in the old one is not at the same place any more.
  expect(field.isConnected).toBe(false);
  expect(typed).toEqual([]);
});

test("another version is typed into the field, so that the undo of the browser knows it", async () => {
  const typed = stubTyping();
  const media = newId();
  const one = { ...segment("Theirs"), media_ids: [media] };
  await finishPull(
    db,
    { since: 0 },
    { rows: [{ entity: "media", id: media, seq: 1, data: storedImage("Cow") }], seq: 0 },
  );
  const id = await openDraft(one);
  const copies = [
    { id: newId(), of: one.id, text: "Mine" },
    { id: newId(), of: media, text: "Boar" },
  ];
  await receive(id, { segments: [one], copies });
  const fields = [screen.getByDisplayValue("Theirs"), await screen.findByDisplayValue("Cow")];
  for (const text of ["Mine", "Boar"]) {
    const notice = (await screen.findByText(text)).closest("aside") as HTMLElement;
    await userEvent.click(within(notice).getByRole("button", { name: "Use this version" }));
    await screen.findByDisplayValue(text);
  }
  expect(typed).toEqual(["Mine", "Boar"]);
  expect(fields.every(({ isConnected }) => isConnected)).toBe(true);
});

test("an undo from an editor that is closed keeps what was written since", async () => {
  await openDraft(segment("One"), segment("Two"));
  await userEvent.click(await screen.findByRole("button", { name: "Remove post 2" }));
  await expectStored("One");
  await userEvent.click(screen.getByRole("link", { name: "Drafts" }));
  await userEvent.click(await screen.findByRole("link", { name: /^One/ }));
  await userEvent.type(await screen.findByDisplayValue("One"), " and more");
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  await expectStored("One and more", "Two");
  await screen.findByDisplayValue("Two");
  screen.getByDisplayValue("One and more");
});

test("an undo comes after everything that was typed before it", async () => {
  await openDraft(segment("One"), segment("Two"));
  await userEvent.click(await screen.findByRole("button", { name: "Remove post 2" }));
  await expectStored("One");
  const text = screen.getByDisplayValue("One");
  for (const value of ["One a", "One an", "One and"]) {
    fireEvent.change(text, { target: { value } });
  }
  fireEvent.click(screen.getByRole("button", { name: "Undo" }));
  await expectStored("One and", "Two");
});

test("a deletion comes after everything that was typed before it, and knows it", async () => {
  const one = segment("Hello");
  const id = await openDraft(one);
  const [first] = await takeBatch(db, 100);
  const text = screen.getByDisplayValue("Hello");
  for (const value of ["Hello w", "Hello world"]) {
    fireEvent.change(text, { target: { value } });
  }
  fireEvent.click(screen.getByRole("button", { name: "Delete" }));
  // The answer to an earlier change of this browser arrives in the meantime.
  const data = { ...NO_CHANNELS, segments: [one], copies: [], deleted_at: null };
  await finishPush(db, {
    results: [{ id: first?.id ?? "", error: null }],
    rows: [{ entity: "post", id, seq: 1, data }],
  });
  await inOrder(async () => {});
  // Otherwise the server would say that the draft was changed on another device.
  const changes = (await db.outbox.toArray()).map(({ change }) => change);
  expect(changes).toMatchObject([
    { type: "save_post", segments: [{ text: "Hello world" }] },
    { type: "delete_post", segments: [{ text: "Hello world" }] },
  ]);
});

test("a deletion does not name a copy that appeared after the click", async () => {
  const one = segment("Hello");
  const id = await openDraft(one);
  let release = () => {};
  inOrder(() => new Promise<void>((resolve) => (release = resolve)));
  fireEvent.click(screen.getByRole("button", { name: "Delete" }));
  await receive(id, { segments: [one], copies: [{ id: newId(), of: one.id, text: "Bye" }] });
  // Another tab goes on with it.
  await savePost(db, id, [one], [{ ...one, text: "Hello you" }]);
  release();
  await inOrder(async () => {});
  // So the server refuses to delete it.
  const last = await db.outbox.orderBy("n").last();
  expect(last?.change).toMatchObject({ type: "delete_post", copies: [] });
});

test("the other version of an alt text can be used", async () => {
  const media = newId();
  const one = { ...segment("Look"), media_ids: [media] };
  const data = storedImage("Cow");
  await finishPull(
    db,
    { since: 0 },
    { rows: [{ entity: "media", id: media, seq: 1, data }], seq: 0 },
  );
  const id = await openDraft(one);
  await receive(id, { segments: [one], copies: [{ id: newId(), of: media, text: "Boar" }] });
  await screen.findByDisplayValue("Cow");
  fireEvent.click(await screen.findByRole("button", { name: "Use this version" }));
  await screen.findByDisplayValue("Boar");
  // A second change after this one could bring the draft back.
  fireEvent.click(screen.getByRole("button", { name: "Delete" }));
  await inOrder(async () => {});
  expect(await posts()).toMatchObject([{ copies: [], deleted_at: expect.any(Number) }]);
});

test("the alt text that a copy replaced comes back with an undo", async () => {
  const media = newId();
  const one = { ...segment("Look"), media_ids: [media] };
  const data = storedImage("Cow");
  await finishPull(
    db,
    { since: 0 },
    { rows: [{ entity: "media", id: media, seq: 1, data }], seq: 0 },
  );
  const id = await openDraft(one);
  await receive(id, { segments: [one], copies: [{ id: newId(), of: media, text: "Boar" }] });
  await userEvent.click(await screen.findByRole("button", { name: "Use this version" }));
  await screen.findByDisplayValue("Boar");
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  await screen.findByDisplayValue("Cow");
  expect(await posts()).toMatchObject([{ copies: [{ of: media, text: "Boar" }] }]);
});

test("an alt text comes back even if its image was removed after it", async () => {
  const media = newId();
  const one = { ...segment("Look"), media_ids: [media] };
  const data = storedImage("Cow");
  await finishPull(
    db,
    { since: 0 },
    { rows: [{ entity: "media", id: media, seq: 1, data }], seq: 0 },
  );
  const id = await openDraft(one);
  await receive(id, { segments: [one], copies: [{ id: newId(), of: media, text: "Boar" }] });
  await userEvent.click(await screen.findByRole("button", { name: "Use this version" }));
  await screen.findByDisplayValue("Boar");
  await userEvent.click(screen.getByRole("button", { name: "Remove image" }));
  await undo();
  await undo();
  await screen.findByDisplayValue("Cow");
  // The server refuses an alt text for an image that is in no post.
  const images = (await db.outbox.toArray()).map(({ change }) =>
    "segments" in change ? mediaOf(change.segments) : change.type,
  );
  expect(images).toEqual([[media], "save_alt_text", [media], "save_alt_text", [media]]);
  expect(await copyTexts()).toEqual(["Boar"]);
});

test("typing an alt text does not load the image again", async () => {
  await openDraft(segment("Look"));
  const createUrl = vi.spyOn(URL, "createObjectURL");
  const file = new File(["bytes"], "pig.png", { type: "image/png" });
  fireEvent.drop(screen.getByRole("textbox", { name: "Text" }), {
    dataTransfer: { files: [file] },
  });
  await userEvent.type(await screen.findByLabelText("Alt text"), "A pig");
  await screen.findByRole("img", { name: "A pig" });
  expect(createUrl).toHaveBeenCalledOnce();
});

test("an image of another device appears when the server answers again", async () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"], shouldAdvanceTime: true });
  try {
    const [one, media] = [segment("Look"), newId()];
    const id = await openDraft(one);
    fetchMock.mockRejectedValue(new TypeError("Failed to fetch"));
    await receive(id, { segments: [{ ...one, media_ids: [media] }] });
    const data = storedImage("A pig");
    await finishPull(
      db,
      { since: 0 },
      { rows: [{ entity: "media", id: media, seq: 2, data }], seq: 0 },
    );
    await screen.findByText(/^This image is not on this device yet/);
    await vi.waitFor(() => expect(fetchMock.mock.lastCall?.[0]).toBe(`/api/media/${media}`));

    fetchMock.mockImplementation(async () => new Response("bytes"));
    await vi.advanceTimersByTimeAsync(10_000);
    await screen.findByRole("img", { name: "A pig" });
  } finally {
    vi.useRealTimers();
  }
});

test("a thread and a post with more than this app would add can still be edited", async () => {
  const segments = Array.from({ length: 101 }, (_, index) => segment(`Post ${index}`));
  const media_ids = Array.from({ length: 51 }, () => newId());
  await openDraft({ ...segment("First"), media_ids }, ...segments);
  await userEvent.type(await screen.findByDisplayValue("First"), "!");
  await vi.waitFor(async () => {
    const [post] = await posts();
    expect(post?.segments[0]).toMatchObject({ text: "First!", media_ids });
    expect(post?.segments).toHaveLength(102);
  });
  expect(screen.queryByRole("button", { name: "Add to thread" })).toBeNull();
});

test("shows a change that the server refused until the user dismisses it", async () => {
  await db.failures.add({
    id: newId(),
    error: "It is too long.",
    change: {
      id: newId(),
      type: "save_post",
      post: newId(),
      base: [],
      segments: [segment("Long")],
      alt_texts: {},
      add_copies: [],
      drop_copies: [],
    },
  });
  render(<App />);
  await screen.findByText("It is too long.");
  screen.getByText("Long");
  screen.getByText(/^1 change was not saved/);
  await userEvent.click(screen.getByRole("button", { name: "Dismiss" }));
  await vi.waitFor(() => expect(screen.queryByText("It is too long.")).toBeNull());
  await screen.findByText("Saved on the server");
  expect(await db.failures.count()).toBe(0);
});

test("shows a refused change that only another version of the app knows", async () => {
  const change = { id: newId(), type: "save_mood", mood: "good" };
  await db.failures.add({ id: newId(), error: "Unknown.", change } as unknown as Failure);
  render(<App />);
  await screen.findByRole("heading", { name: "A change was not saved" });
  screen.getByText("Unknown.");
  await userEvent.click(screen.getByRole("button", { name: "Dismiss" }));
  await screen.findByText("Saved on the server");
});

test("the status line keeps its place until the status is known", async () => {
  const { container } = render(<SyncStatus offline={false} />);
  expect(container.querySelector(".sync-status")?.textContent?.trim()).toBe("");
  await screen.findByText("Saved on the server");
});

test("half an emoji stays in the field, and only there", async () => {
  const one = segment("Nice");
  const id = await openDraft(one);
  const field = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Text" });
  const type = (value: string) => fireEvent.change(field, { target: { value } });
  // Some keyboards send an emoji like this.
  type("Nice \ud83d");
  await expectStored("Nice \ufffd");
  await receive(id, { segments: [{ ...one, text: "Nice \ufffd" }] });
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(field.isConnected).toBe(true);
  expect(field.value).toBe("Nice \ud83d");
  type("Nice \ud83d\udc37");
  await expectStored("Nice 🐷");
});
