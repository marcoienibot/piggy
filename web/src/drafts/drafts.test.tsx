import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { SyncStatus } from "../SyncStatus";
import {
  type Copy,
  db,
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
  return id;
}

/** A version of the post that comes from the server. */
async function receive(id: string, post: Partial<Post>) {
  await db.outbox.clear();
  const data = { ...NO_CHANNELS, segments: [], copies: [], deleted_at: null, ...post };
  await finishPull(db, { since: 0 }, { rows: [{ entity: "post", id, seq: 1, data }], seq: 0 });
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

test("lists the newest draft first", async () => {
  for (const [age, text] of [
    [2, "Second"],
    [1, "Newest"],
    [3, "Oldest"],
  ] as const) {
    await savePost(db, newId(Date.now() - age * 1000), [], [segment(text), segment("")]);
  }
  render(<App />);
  await screen.findByText("Newest");
  const items = screen.getAllByRole("listitem").map((item) => item.textContent);
  expect(items[0]).toMatch(/^Newest.*2 posts/);
  expect(items[1]).toMatch(/^Second/);
  expect(items[2]).toMatch(/^Oldest/);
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
  expect(focus).toHaveBeenLastCalledWith({ preventScroll: true });
  // The one that was opened, and not the heading far above.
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

test("deletes a draft and brings it back", async () => {
  await savePost(db, newId(), [], [segment("Hello")]);
  render(<App />);
  await userEvent.click(await screen.findByRole("button", { name: "Delete draft: Hello" }));
  await screen.findByText("No drafts yet");
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  await screen.findByRole("link", { name: /^Hello/ });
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

test("writes a thread: adds, moves and removes posts", async () => {
  await openDraft(segment("One"));
  await userEvent.click(screen.getByRole("button", { name: "Add a post to the thread" }));
  expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Text of post 2" }));
  await userEvent.keyboard("Two");
  await expectStored("One", "Two");

  await userEvent.click(screen.getByRole("button", { name: "Move post 2 up" }));
  await expectStored("Two", "One");
  // The first post cannot go up any further, so the focus goes to the other arrow.
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Move post 1 down" }));

  await userEvent.click(screen.getByRole("button", { name: "Remove post 1" }));
  await expectStored("One");
  await userEvent.click(screen.getByRole("button", { name: "Undo" }));
  await expectStored("Two", "One");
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
  await userEvent.click(notice.getByRole("button", { name: "Use this version" }));
  await expectStored("Mine");
  await vi.waitFor(() => expect(screen.queryByRole("complementary")).toBeNull());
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
});

test("text copied from an office app is not pasted as an image", async () => {
  await openDraft(segment("Look"));
  const file = new File(["bytes"], "image.png", { type: "image/png" });
  const text = screen.getByRole("textbox", { name: "Text" });
  const wasHandled = !fireEvent.paste(text, {
    clipboardData: { files: [file], types: ["text/plain", "Files"] },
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

test("a change that could not be stored is part of the next one, even if that was typed already", async () => {
  const one = segment("Hello");
  const id = await openDraft(one);
  await receive(id, { segments: [one] });
  vi.spyOn(db.rows, "put").mockRejectedValueOnce(new Error("Quota exceeded"));
  const text = await screen.findByDisplayValue("Hello");
  fireEvent.change(text, { target: { value: "Hello big" } });
  fireEvent.change(text, { target: { value: "Hello big world" } });
  await expectStored("Hello big world");
  // With "Hello big" as the base, the server would not get to know that "big" is new.
  expect(await db.outbox.toArray()).toMatchObject([{ change: { base: [one] } }]);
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
  await screen.findByRole("button", { name: "Undo" });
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
  await screen.findByRole("button", { name: "Undo" });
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
  await screen.findByRole("button", { name: "Undo" });
  expect(await posts()).toMatchObject([{ copies: [], deleted_at: expect.any(Number) }]);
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
  expect(screen.queryByRole("button", { name: "Add a post to the thread" })).toBeNull();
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

test("the status line keeps its place until the status is known", async () => {
  const { container } = render(<SyncStatus offline={false} />);
  expect(container.querySelector(".sync-status")?.textContent?.trim()).toBe("");
  await screen.findByText("Saved on the server");
});
