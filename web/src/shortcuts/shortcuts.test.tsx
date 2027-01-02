import { createEvent, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { App } from "../App";
import { MAX_SEGMENTS } from "../drafts/limits";
import { channelLike, receive } from "../publish/testing";
import { db } from "../sync/db";
import { newId } from "../sync/ids";
import { addChannel, inOrder, savePost } from "../sync/mutations";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";

// A page with as many posts as there can be is slow to search through.
vi.mock("../drafts/limits", async (load) => ({ ...(await load<object>()), MAX_SEGMENTS: 5 }));

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
});
afterEach(closeBrowser);

const heading = (name: string) => screen.findByRole("heading", { level: 1, name });
const textbox = () => screen.findByRole<HTMLTextAreaElement>("textbox", { name: "Text" });
const list = () => screen.findByRole("dialog", { name: "Keyboard shortcuts" });
/** That of the menu, or the one in the settings. */
const openButton = (place: "navigation" | "main") =>
  within(screen.getByRole(place)).findByRole("button", { name: "Keyboard shortcuts" });

function show(path: string) {
  history.replaceState(null, "", path);
  render(<App />);
}

/** Presses a key where the focus is, and returns whether the browser may still do something with it. */
function press(key: string, init: KeyboardEventInit = {}) {
  return fireEvent.keyDown(document.activeElement ?? document.body, { key, ...init });
}

/** A draft that can be published. */
async function storeDraft(...texts: string[]) {
  const id = newId();
  const all = texts.length > 0 ? texts : ["Hello"];
  await savePost(
    db,
    id,
    [],
    all.map((text) => ({ id: newId(), text, media_ids: [] })),
  );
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
  ["e", "/settings", "Settings: Accounts"],
])("g and then %s opens %s", async (key, path, title) => {
  show(path === "/drafts" ? "/settings" : "/drafts");
  await heading(path === "/drafts" ? "Settings: Accounts" : "Drafts");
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

test.each([
  // Of g, e, n, / and ?. The last one is with Shift.
  ["Russian", ["п", "у", "т"]],
  ["Greek", ["γ", "ε", "ν"]],
  ["Hebrew", ["ע", "ק", "מ"]],
  ["Arabic", ["ل", "ث", "ى", "ظ", "؟"]],
  // The first two are no letters of their own.
  ["Hindi", ["ु", "ा", "ल", "य"]],
])(
  "single keys work on a keyboard for %s",
  async (_, [g = "", e = "", n = "", slash, question]) => {
    await storeDraft();
    show("/drafts");
    const search = await screen.findByRole("searchbox");
    if (slash) {
      expect(press(slash, { code: "Slash" })).toBe(false);
      expect(document.activeElement).toBe(search);
      // There, it is a letter.
      expect(press(slash, { code: "Slash" })).toBe(true);
      search.blur();
    }
    if (question) {
      press(question, { code: "Slash", shiftKey: true });
      await list();
      await userEvent.click(screen.getByRole("button", { name: "Close" }));
    }
    press(g, { code: "KeyG" });
    press(e, { code: "KeyE" });
    await heading("Settings: Accounts");
    // With Caps Lock.
    expect(press(n.toUpperCase(), { code: "KeyN" })).toBe(false);
    await textbox();
  },
);

test.each([
  ["§", { code: "Slash", shiftKey: true }],
  ["¿", { code: "Slash" }],
  ["€", { code: "KeyN" }],
  ["”", { code: "KeyN" }],
  ["¬", { code: "KeyN" }],
  // With AltGr, a key can also write a letter.
  ["µ", { code: "KeyN", modifierAltGraph: true }],
  ["ν", { code: "KeyN", modifierAltGraph: true }],
])("%s is only itself on the key of a shortcut", async (key, init) => {
  await storeDraft();
  show("/drafts");
  await screen.findByRole("searchbox");
  expect(press(key, init)).toBe(true);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(location.pathname).toBe("/drafts");
  expect(document.activeElement).not.toBe(screen.getByRole("searchbox"));
});

test("the letter on the key counts, not its place", async () => {
  await deleteDrafts(["A", "B"], ["B"]);
  // Dvorak, AZERTY, and a letter that only some languages have.
  for (const [key, code] of [
    [";", "KeyZ"],
    ["w", "KeyZ"],
    ["ż", "KeyZ"],
  ] as const) {
    expect(press(key, { ctrlKey: true, code })).toBe(true);
  }
  press("g", { code: "KeyU" });
  press("e", { code: "KeyD" });
  await heading("Settings: Accounts");
  expect(press("z", { ctrlKey: true, code: "KeyW" })).toBe(false);
});

test("the settings are another step in the history than their address book", async () => {
  show("/settings/general#address-book");
  await heading("Settings: General");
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
  await heading("Settings: Accounts");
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
  await heading("Settings: Accounts");
  expect(press("/")).toBe(true);
});

test("letters do nothing where the user writes or chooses something", async () => {
  show("/drafts");
  await heading("Drafts");
  const fields = document.body.appendChild(document.createElement("div"));
  fields.innerHTML = `<input><input type="search"><input type="password"><input type="time">
    <input type="datetime-local"><textarea></textarea><select></select>
    <p contenteditable tabindex="0"></p><p contenteditable="plaintext-only" tabindex="0"></p>`;
  const all = fields.querySelectorAll<HTMLElement>("input, textarea, select, p");
  expect(all).toHaveLength(9);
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
  show("/settings/general");
  (await openButton("main")).focus();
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

  // Without an account, there is nothing to choose either.
  await db.rows.where("entity").equals("channel").delete();
  await userEvent.keyboard("n");
  await screen.findByText(/^To publish this, add an account/);
  (await textbox()).focus();
  expect(press("Enter", { ctrlKey: true })).toBe(true);
  expect(document.activeElement).toBe(await textbox());
});

test("Ctrl+Enter goes to the channels of a draft that has none", async () => {
  await receive("channel", channelLike({}));
  await receive("channel", channelLike({ platform: "linkedin" }));
  show(`/drafts/${newId()}`);
  (await textbox()).focus();
  expect(press("Enter", { ctrlKey: true })).toBe(false);
  const [first] = await screen.findAllByRole<HTMLInputElement>("checkbox");
  expect(document.activeElement).toBe(first);
  // It is the user who chooses.
  expect(first?.checked).toBe(false);
  await userEvent.keyboard(" ");
  await screen.findByRole("heading", { name: "Publish" });
  expect(press("Enter", { ctrlKey: true })).toBe(false);
  expect(document.activeElement?.textContent).toBe("Publish");
});

const textOf = (post: number) => screen.findByRole("textbox", { name: `Text of post ${post}` });
const thread = () =>
  [...document.querySelectorAll<HTMLTextAreaElement>(".tagging textarea")].map(
    ({ value }) => value,
  );
const ADD = { ctrlKey: true, shiftKey: true, code: "Enter" };

test.each([ADD, { ...ADD, ctrlKey: false, metaKey: true }])(
  "%o adds a post below the one with the focus, once while it is held down",
  async (init) => {
    show(await storeDraft("One", "Two"));
    await screen.findByRole("button", { name: "Publish now on Mastodon" });
    (await textOf(1)).focus();
    expect(press("Enter", init)).toBe(false);
    expect(thread()).toEqual(["One", "", "Two"]);
    expect(document.activeElement).toBe(await textOf(2));
    // Also after the other keys are up. In the new post, it would be a new line.
    expect(press("Enter", { ...init, repeat: true })).toBe(false);
    expect(press("Enter", { code: "Enter", repeat: true })).toBe(false);
    expect(thread()).toEqual(["One", "", "Two"]);

    // Everything in a post belongs to it.
    screen.getByRole("button", { name: "Move post 2 down" }).focus();
    press("Enter", init);
    expect(document.activeElement).toBe(await textOf(3));
    await userEvent.keyboard("New");
    expect(thread()).toEqual(["One", "", "New", "Two"]);
    expect(await isPublishing()).toBe(false);
  },
);

test("Ctrl+Shift+Enter adds a post at the end if the last one has the focus, or none", async () => {
  show(await storeDraft("One"));
  const publish = await screen.findByRole("button", { name: "Publish now on Mastodon" });
  (await textbox()).focus();
  expect(press("Enter", ADD)).toBe(false);
  expect(document.activeElement).toBe(await textOf(2));
  await userEvent.keyboard("Two");
  // The browser would take it for a click.
  publish.focus();
  expect(press("Enter", ADD)).toBe(false);
  expect(document.activeElement).toBe(await textOf(3));
  expect(thread()).toEqual(["One", "Two", ""]);
  expect(await isPublishing()).toBe(false);
});

test("Ctrl+Shift+Enter in the tab of a channel adds a post only there", async () => {
  const draft = await storeDraft("One", "Two");
  show(draft);
  await userEvent.click(await screen.findByRole("tab", { name: /^Mastodon/ }));
  (await textOf(1)).focus();
  expect(press("Enter", ADD)).toBe(false);
  expect(document.activeElement).toBe(await textOf(2));
  await screen.findByText(/^This text is only for Mastodon/);
  expect(thread()).toEqual(["One", "", "Two"]);
  await userEvent.click(await screen.findByRole("tab", { name: /^All/ }));
  expect(thread()).toEqual(["One", "Two"]);
});

test("Ctrl+Shift+Enter does nothing with an input method, in a full thread, and without a draft", async () => {
  const texts = Array.from({ length: MAX_SEGMENTS }, (_, index) => `${index}`);
  const path = await storeDraft(...texts);
  show(path);
  const publish = await screen.findByRole("button", { name: "Publish now on Mastodon" });
  expect(screen.queryByRole("button", { name: /^Add (to thread|a post)/ })).toBeNull();
  for (const place of [await textOf(1), publish]) {
    place.focus();
    expect(press("Enter", ADD)).toBe(false);
    expect(document.activeElement).toBe(place);
  }
  expect(thread()).toEqual(texts);

  await userEvent.click(screen.getByRole("button", { name: "Remove post 1" }));
  (await textOf(1)).focus();
  expect(press("Enter", { ...ADD, isComposing: true })).toBe(true);
  expect(thread()).toHaveLength(MAX_SEGMENTS - 1);
  screen.getByRole("link", { name: "Drafts" }).focus();
  expect(press("Enter", ADD)).toBe(true);
  expect(thread()).toHaveLength(MAX_SEGMENTS - 1);

  press("g");
  press("s");
  await heading("Scheduled");
  expect(press("Enter", ADD)).toBe(true);
});

const link = (name: string) => screen.findByRole("link", { name: new RegExp(`^${name}`) });
const undoButtons = () => screen.queryAllByRole<HTMLButtonElement>("button", { name: "Undo" });
const drafts = () =>
  [...document.querySelectorAll(".preview")].map(({ textContent }) => textContent).sort();

/** Opens the list with these drafts, and deletes some of them. */
async function deleteDrafts(texts: string[], deleted: string[]) {
  for (const text of texts) {
    await savePost(db, newId(), [], [{ id: newId(), text, media_ids: [] }]);
  }
  show("/drafts");
  for (const text of deleted) {
    (await screen.findByRole("button", { name: `Delete draft: ${text}` })).focus();
    await userEvent.keyboard("{Enter}");
    await vi.waitFor(() => expect(drafts()).not.toContain(text));
  }
  expect(undoButtons()).toHaveLength(deleted.length);
}

test.each<[string, string, KeyboardEventInit]>([
  ["Ctrl+Z", "z", { ctrlKey: true }],
  ["Cmd+Z", "z", { metaKey: true }],
  ["Ctrl+Z with Caps Lock", "Z", { ctrlKey: true }],
  ["Ctrl+Z on a Russian keyboard", "я", { ctrlKey: true, code: "KeyZ" }],
  // Some keyboards of a Mac write Latin letters with Cmd.
  ["Cmd+Z on a Russian keyboard", "z", { metaKey: true, code: "KeyZ" }],
])("%s brings back what was deleted, one after the other", async (_, key, init) => {
  await deleteDrafts(["A", "B", "C", "D"], ["B", "C", "D"]);
  const left = await link("A");
  expect(document.activeElement).toBe(left);
  for (const there of [
    ["A", "D"],
    ["A", "C", "D"],
    ["A", "B", "C", "D"],
  ]) {
    expect(press(key, init)).toBe(false);
    await vi.waitFor(() => expect(drafts()).toEqual(there));
    await vi.waitFor(() => expect(undoButtons()).toHaveLength(4 - there.length));
    // What had the focus before the older ones is gone, but this is still there.
    expect(document.activeElement).toBe(left);
  }
  // The browser can have something to undo when there is nothing here.
  expect(press(key, init)).toBe(true);
});

test("Ctrl+Z only undoes once while it is held down or busy", async () => {
  await deleteDrafts(["A", "B", "C"], ["B", "C"]);
  let release = () => {};
  const gate = new Promise<void>((resolve) => (release = resolve));
  inOrder(() => gate);
  onTestFinished(release);
  expect(press("z", { ctrlKey: true, code: "KeyZ" })).toBe(false);
  expect(undoButtons().map(({ disabled }) => disabled)).toEqual([false, true]);
  // The browser would undo a text, also if another key goes down in between.
  expect(press("z", { ctrlKey: true, code: "KeyZ", repeat: true })).toBe(false);
  press("Shift", { ctrlKey: true, shiftKey: true, code: "ShiftLeft" });
  expect(press("z", { ctrlKey: true, code: "KeyZ", repeat: true })).toBe(false);
  expect(press("z", { ctrlKey: true })).toBe(false);
  release();
  await vi.waitFor(() => expect(undoButtons()).toHaveLength(1));
  expect(press("z", { ctrlKey: true, repeat: true })).toBe(false);
  await inOrder(async () => {});
  expect(undoButtons().map(({ disabled }) => disabled)).toEqual([false]);
  expect(drafts()).toEqual(["A", "C"]);
});

test("Ctrl+Z is left to the browser in a field, with Shift, with Alt and behind the list", async () => {
  await deleteDrafts(["A", "B"], ["B"]);
  (await screen.findByRole("searchbox")).focus();
  expect(press("z", { ctrlKey: true })).toBe(true);
  expect(press("z", { ctrlKey: true, repeat: true })).toBe(true);
  (await link("A")).focus();
  // A Mac says "z" for Shift+Cmd+Z, and so does Caps Lock with Shift.
  expect(press("z", { metaKey: true, shiftKey: true })).toBe(true);
  expect(press("Z", { ctrlKey: true, shiftKey: true })).toBe(true);
  expect(press("z", { ctrlKey: true, altKey: true })).toBe(true);
  press("?");
  await list();
  expect(press("z", { ctrlKey: true })).toBe(true);
  await userEvent.click(screen.getByRole("button", { name: "Close" }));
  expect(undoButtons().map(({ disabled }) => disabled)).toEqual([false]);
  expect(drafts()).toEqual(["A"]);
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
    "Go to “Publish” in a draft, or to the channels if none is chosenCtrl+Enter",
    "Add a post to the thread, below the one that you are inCtrl+Shift+Enter",
    "Press the newest “Undo”Ctrl+Z",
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

test.each([
  ["/drafts", "No drafts yet"],
  ["/scheduled", "Nothing scheduled"],
  ["/published", "Nothing published yet"],
  ["/settings", "Settings: Accounts"],
  [`/drafts/${newId()}`, "Draft"],
])("the icon in the menu opens the list on %s, and gets the focus back", async (path, name) => {
  show(path);
  // The focus goes to the heading again when a page turns out to be empty. A browser keeps it in the dialog.
  await screen.findByRole("heading", { name });
  const open = await openButton("navigation");
  await userEvent.click(open);
  await list();
  await userEvent.keyboard("{Tab}{Enter}");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(document.activeElement).toBe(open);
  // At once again, with the mouse and with the keyboard.
  await userEvent.click(open);
  await list();
  await userEvent.keyboard("{Tab}{Enter}");
  await userEvent.keyboard("{Enter}");
  await list();
});

test("the icon in the menu works right after a link has opened the page", async () => {
  show("/drafts");
  await heading("Drafts");
  await userEvent.click(screen.getByRole("link", { name: "Settings" }));
  await userEvent.click(await openButton("navigation"));
  await list();
  expect(location.pathname).toBe("/settings");
});

test("the list goes away with the page on which it was opened", async () => {
  show("/drafts");
  await heading("Drafts");
  press("g");
  press("e");
  await heading("Settings: Accounts");
  press("?");
  await list();
  history.back();
  const title = await heading("Drafts");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(document.activeElement).toBe(title);
  // It does not come back with the page either.
  history.forward();
  await heading("Settings: Accounts");
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("the focus comes back if the list goes away, but not what is behind it", async () => {
  show("/settings/general#address-book");
  // It has a form that takes the focus when it opens.
  const name = await screen.findByRole("textbox", { name: "Name" });
  await vi.waitFor(() => expect(document.activeElement).toBe(name));
  const open = await openButton("main");
  open.focus();
  // Another step in the history, and still the same page.
  fireEvent.click(screen.getByRole("link", { name: "General" }));
  press("?");
  await list();
  history.back();
  await vi.waitFor(() => expect(location.hash).toBe("#address-book"));
  await vi.waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(document.activeElement).toBe(open);
});

test("single keys can be turned off, and the settings still show them", async () => {
  const draft = await storeDraft();
  show("/settings/general");
  // Not with the mouse, which cannot press anything right after a dialog opened or closed.
  const open = async () => fireEvent.click(await openButton("main"));
  const box = () =>
    screen.getByRole<HTMLInputElement>("checkbox", { name: "Use single keys as shortcuts" });
  await open();
  fireEvent.click(box());
  expect(box().checked).toBe(false);
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  for (const key of ["n", "?", "g", "d"]) {
    expect(press(key)).toBe(true);
  }
  expect(location.pathname).toBe("/settings/general");

  // Also the next time.
  screen.getByRole("link", { name: "Drafts" }).click();
  await userEvent.click(await screen.findByRole("link", { name: /^Hello/ }));
  expect(location.pathname).toBe(draft);
  await screen.findByRole("button", { name: "Publish now on Mastodon" });
  (await textbox()).focus();
  expect(press("Enter", { ctrlKey: true })).toBe(false);
  await userEvent.click(screen.getByRole("button", { name: "Delete" }));
  await screen.findByRole("button", { name: "Undo" });
  expect(press("z", { ctrlKey: true })).toBe(false);
  await link("Hello");

  await userEvent.click(screen.getByRole("link", { name: "Settings" }));
  await userEvent.click(screen.getByRole("link", { name: "General" }));
  await open();
  expect(box().checked).toBe(false);
  fireEvent.click(box());
  fireEvent.click(screen.getByRole("button", { name: "Close" }));
  press("n");
  await textbox();
});
