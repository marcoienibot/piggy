import { createEvent, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { channelLike, receive } from "../publish/testing";
import { db } from "../sync/db";
import { newId } from "../sync/ids";
import { addChannel, savePost } from "../sync/mutations";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
});
afterEach(closeBrowser);

const heading = (name: string) => screen.findByRole("heading", { level: 1, name });
const textbox = () => screen.findByRole<HTMLTextAreaElement>("textbox", { name: "Text" });
const list = () => screen.findByRole("dialog", { name: "Keyboard shortcuts" });

function show(path: string) {
  history.replaceState(null, "", path);
  render(<App />);
}

/** Presses a key where the focus is, and returns whether the browser may still do something with it. */
function press(key: string, init: KeyboardEventInit = {}) {
  return fireEvent.keyDown(document.activeElement ?? document.body, { key, ...init });
}

/** A draft that can be published. */
async function storeDraft() {
  const id = newId();
  await savePost(db, id, [], [{ id: newId(), text: "Hello", media_ids: [] }]);
  const mastodon = { service: "direct", platform: "mastodon", name: "Bakery" } as const;
  await addChannel(db, id, await receive("channel", channelLike(mastodon)), {});
  return `/drafts/${id}`;
}

const isOnItsWay = async (type: string) =>
  (await db.outbox.toArray()).some(({ change }) => change.type === type);
const isPublishing = () => isOnItsWay("publish");

test.each(["/drafts", "/scheduled", "/published", "/settings", `/drafts/${newId()}`])(
  "n on %s starts a new draft, and does not write there",
  async (path) => {
    show(path);
    const [before] = await screen.findAllByRole("heading", { level: 1 });
    before?.focus();
    expect(press("n")).toBe(false);
    await vi.waitFor(() => expect(location.pathname).not.toBe(path));
    await vi.waitFor(async () => expect(document.activeElement).toBe(await textbox()));
    // It is still held down.
    expect(press("n", { repeat: true })).toBe(false);
    expect((await textbox()).value).toBe("");
    // The next one is for the text.
    expect(press("n")).toBe(true);
    expect(press("n", { repeat: true })).toBe(true);
  },
);

test.each([
  ["d", "/drafts", "Drafts"],
  ["s", "/scheduled", "Scheduled"],
  ["p", "/published", "Published"],
  ["e", "/settings", "Settings"],
])("g and then %s opens %s", async (key, path, title) => {
  show(path === "/drafts" ? "/settings" : "/drafts");
  await heading(path === "/drafts" ? "Settings" : "Drafts");
  press("g");
  press(key);
  await heading(title);
  expect(location.pathname).toBe(path);
  // The same page is not another step in the history.
  const { length } = history;
  press("g");
  press(key);
  expect(history.length).toBe(length);
});

test("the settings are another step in the history than their address book", async () => {
  show("/settings#address-book");
  await heading("Settings");
  const { length } = history;
  press("g");
  press("e");
  expect(location.hash).toBe("");
  expect(history.length).toBe(length + 1);
});

test("g only waits for the next key, and not for long", async () => {
  show("/drafts");
  await heading("Drafts");
  for (const key of ["x", "Shift", "Escape"]) {
    press("g");
    press(key);
    press("e");
  }
  const clock = vi.spyOn(Date, "now");
  press("g");
  clock.mockReturnValue(Date.now() + 2_000);
  press("e");
  expect(location.pathname).toBe("/drafts");
  // The second one starts again.
  press("g");
  press("g");
  press("e");
  await heading("Settings");
});

test("/ goes to the search, also with Shift, and marks what is there", async () => {
  await storeDraft();
  show("/drafts?q=hello");
  const search = await screen.findByRole<HTMLInputElement>("searchbox");
  expect(press("/", { shiftKey: true })).toBe(false);
  expect(document.activeElement).toBe(search);
  expect([search.selectionStart, search.selectionEnd]).toEqual([0, 5]);
  expect(press("/", { repeat: true, shiftKey: true })).toBe(false);
  expect(press("/")).toBe(true);
});

test("/ is left to the browser on a page without a search", async () => {
  show("/settings");
  await heading("Settings");
  expect(press("/")).toBe(true);
});

test("letters do nothing where the user writes or chooses something", async () => {
  show("/drafts");
  await heading("Drafts");
  const fields = document.body.appendChild(document.createElement("div"));
  fields.innerHTML = `<input><input type="search"><input type="password"><input type="time">
    <input type="datetime-local"><textarea></textarea><select></select>
    <p contenteditable tabindex="0"></p><p contenteditable="plaintext-only" tabindex="0"></p>
    <div class="people-to-tag"><button></button></div>`;
  const all = fields.querySelectorAll<HTMLElement>("input, textarea, select, p, button");
  expect(all).toHaveLength(10);
  for (const field of all) {
    field.focus();
    expect(document.activeElement).toBe(field);
    for (const key of ["n", "/", "?", "g", "e"]) {
      expect(press(key)).toBe(true);
    }
  }
  fields.remove();
  expect(location.pathname).toBe("/drafts");
  expect(screen.queryByRole("dialog")).toBeNull();
});

test.each(['<input type="checkbox">', '<input type="radio">', "<button>", '<a href="/">Link</a>'])(
  "letters work with the focus on %s",
  async (html) => {
    show("/drafts");
    await heading("Drafts");
    const box = document.body.appendChild(document.createElement("div"));
    box.innerHTML = html;
    (box.firstElementChild as HTMLElement).focus();
    press("?");
    box.remove();
    await list();
  },
);

test.each<[string, KeyboardEventInit]>([
  ["Ctrl", { ctrlKey: true }],
  ["Cmd", { metaKey: true }],
  ["Alt", { altKey: true }],
  ["AltGr on Windows", { ctrlKey: true, altKey: true }],
  ["an input method", { isComposing: true }],
])("letters do nothing with %s", async (_, init) => {
  await storeDraft();
  show("/drafts");
  await screen.findByRole("searchbox");
  for (const key of ["n", "/", "?", "g"]) {
    expect(press(key, init)).toBe(true);
  }
  press("e");
  expect(location.pathname).toBe("/drafts");
  expect(document.activeElement?.tagName).toBe("H1");
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("a key that is held down only counts where it was pressed", async () => {
  await storeDraft();
  show("/drafts");
  const search = await screen.findByRole("searchbox");
  // Since before the page was there.
  for (const key of ["n", "/", "?", "g"]) {
    expect(press(key, { repeat: true })).toBe(false);
  }
  press("e");
  expect(document.activeElement?.tagName).toBe("H1");
  // With Shift, it becomes another key.
  press("/");
  expect(document.activeElement).toBe(search);
  press("Shift", { shiftKey: true });
  expect(press("?", { shiftKey: true, repeat: true })).toBe(false);
  // These are there to move the focus, and an undo goes to the field that it changes.
  for (const [key, init] of [["Tab"], ["ArrowRight"], ["z", { ctrlKey: true }]] as const) {
    press(key, init);
    screen.getByRole("link", { name: "Settings" }).focus();
    expect(press(key, { ...init, repeat: true })).toBe(true);
    search.focus();
  }

  press("Escape");
  (document.activeElement as HTMLElement).blur();
  press("N", { shiftKey: true });
  await vi.waitFor(async () => expect(document.activeElement).toBe(await textbox()));
  expect(press("n", { repeat: true })).toBe(false);
});

test("the Enter that closes the list does not go on in what has the focus then", async () => {
  show(await storeDraft());
  const remove = await screen.findByRole("button", { name: "Delete" });
  remove.focus();
  await userEvent.keyboard("?{Tab}");
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Close" }));
  await userEvent.keyboard("{Enter>5/}");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(document.activeElement).toBe(remove);
  await userEvent.keyboard("{Enter}");
  await vi.waitFor(async () => expect(await isOnItsWay("delete_post")).toBe(true));
});

test("the Enter that opens or closes the list in the settings does that once", async () => {
  show("/settings");
  (await screen.findByRole("button", { name: "Keyboard shortcuts" })).focus();
  await userEvent.keyboard("{Enter>5/}");
  await list();
  await userEvent.keyboard("{Tab}{Enter>4/}");
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("an event without a key is ignored", async () => {
  show("/drafts");
  await heading("Drafts");
  const fail = vi.fn((event: Event) => event.preventDefault());
  window.addEventListener("error", fail);
  // From the autofill of Chrome.
  fireEvent(document.body, new Event("keydown", { bubbles: true }));
  window.removeEventListener("error", fail);
  expect(fail).not.toHaveBeenCalled();
});

test("a key that something else has used does nothing, and g forgets", async () => {
  show("/drafts");
  await heading("Drafts");
  const used = createEvent.keyDown(document.body, { key: "n" });
  used.preventDefault();
  press("g");
  fireEvent(document.body, used);
  press("e");
  expect(location.pathname).toBe("/drafts");
});

test("there are no shortcuts before the user is signed in", async () => {
  localStorage.clear();
  fetchMock.mockImplementation(async () => session("signed_out"));
  show("/drafts");
  await heading("Sign in");
  (document.activeElement as HTMLElement).blur();
  expect(press("n")).toBe(true);
  expect(press("?")).toBe(true);
  expect(location.pathname).toBe("/drafts");
});

test.each([{ ctrlKey: true }, { metaKey: true }])(
  "%o and Enter goes from the text to the heading of the panel, and never publishes",
  async (init) => {
    show(await storeDraft());
    const publish = await screen.findByRole("button", { name: "Publish now on Mastodon" });
    const title = screen.getByRole("heading", { name: "Publish" });
    (await textbox()).focus();
    expect(press("Enter", init)).toBe(false);
    expect(document.activeElement).toBe(title);
    // Held down, also after the other key is up, and then pressed again.
    expect(press("Enter", { ...init, repeat: true })).toBe(false);
    expect(press("Enter", { repeat: true })).toBe(false);
    expect(press("Enter", init)).toBe(false);
    // On a button, the browser would take it for a click.
    publish.focus();
    expect(press("Enter", init)).toBe(false);
    expect(document.activeElement).toBe(title);
    expect(await isPublishing()).toBe(false);

    // Without Ctrl, everything is as it was.
    await userEvent.tab();
    expect(document.activeElement).toBe(screen.getByRole("radio", { name: "Now" }));
    await userEvent.tab();
    expect(document.activeElement).toBe(publish);
    await userEvent.keyboard("{Enter}");
    await vi.waitFor(async () => expect(await isPublishing()).toBe(true));
  },
);

test("Ctrl+Enter is left to the browser on a link, and where there is nothing to publish", async () => {
  show(await storeDraft());
  await screen.findByRole("button", { name: "Publish now on Mastodon" });
  screen.getByRole("link", { name: "Drafts" }).focus();
  expect(press("Enter", { ctrlKey: true })).toBe(true);

  await userEvent.keyboard("n");
  (await textbox()).focus();
  expect(press("Enter", { ctrlKey: true })).toBe(true);
  expect(document.activeElement).toBe(await textbox());
});

test("? shows all shortcuts, and nothing else works until the list is closed", async () => {
  show("/drafts");
  await heading("Drafts");
  press("?", { shiftKey: true });
  const dialog = await list();
  expect(document.activeElement?.textContent).toBe("Keyboard shortcuts");
  const rows = within(dialog).getAllByRole("listitem");
  expect(rows.map(({ textContent }) => textContent)).toEqual([
    "New draftn",
    "Search/",
    "Go to “Publish” in a draftCtrl+Enter",
    "Go to Draftsg then d",
    "Go to Scheduledg then s",
    "Go to Publishedg then p",
    "Go to Settingsg then e",
    "Show this list?",
  ]);
  expect(press("n")).toBe(true);
  await userEvent.click(within(dialog).getByRole("button", { name: "Close" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(location.pathname).toBe("/drafts");
  press("n");
  await textbox();
});

test("the list goes away with the page on which it was opened", async () => {
  show("/drafts");
  await heading("Drafts");
  press("g");
  press("e");
  await heading("Settings");
  press("?");
  await list();
  history.back();
  const title = await heading("Drafts");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(document.activeElement).toBe(title);
  // It does not come back with the page either.
  history.forward();
  await heading("Settings");
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("the focus comes back if the list goes away, but not what is behind it", async () => {
  show("/settings#address-book");
  // It has a form that takes the focus when it opens.
  const name = await screen.findByRole("textbox", { name: "Name" });
  await vi.waitFor(() => expect(document.activeElement).toBe(name));
  const open = screen.getByRole("button", { name: "Keyboard shortcuts" });
  open.focus();
  press("g");
  press("e");
  press("?");
  await list();
  history.back();
  await vi.waitFor(() => expect(location.hash).toBe("#address-book"));
  await vi.waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(document.activeElement).toBe(open);
});

test("single keys can be turned off, and the settings still show them", async () => {
  const draft = await storeDraft();
  show("/settings");
  const open = async () =>
    userEvent.click(await screen.findByRole("button", { name: "Keyboard shortcuts" }));
  const box = () =>
    screen.getByRole<HTMLInputElement>("checkbox", { name: "Use single keys as shortcuts" });
  await open();
  await userEvent.click(box());
  expect(box().checked).toBe(false);
  await userEvent.click(screen.getByRole("button", { name: "Close" }));
  for (const key of ["n", "?", "g", "d"]) {
    expect(press(key)).toBe(true);
  }
  expect(location.pathname).toBe("/settings");

  // Also the next time.
  screen.getByRole("link", { name: "Drafts" }).click();
  await userEvent.click(await screen.findByRole("link", { name: /^Hello/ }));
  expect(location.pathname).toBe(draft);
  await screen.findByRole("button", { name: "Publish now on Mastodon" });
  (await textbox()).focus();
  expect(press("Enter", { ctrlKey: true })).toBe(false);

  screen.getByRole("link", { name: "Settings" }).click();
  await open();
  expect(box().checked).toBe(false);
  await userEvent.click(box());
  await userEvent.click(screen.getByRole("button", { name: "Close" }));
  press("n");
  await textbox();
});
