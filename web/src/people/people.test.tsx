import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { changeField } from "../drafts/changeField";
import { channelLike, deliveryLike, receive, sendAll, storedPost } from "../publish/testing";
import { now } from "../publish/time";
import {
  type Channel,
  type Delivery,
  db,
  type Mutation,
  type Person,
  type Post,
  type Publish,
  type SavePerson,
  type WireRow,
} from "../sync/db";
import { newId } from "../sync/ids";
import { addChannel, savePost } from "../sync/mutations";
import { finishPush, takeBatch } from "../sync/outbox";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";
import { loadPeople } from "./people";

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
});
afterEach(async () => {
  Reflect.deleteProperty(document, "execCommand");
  await closeBrowser();
});

const X = channelLike({});
const LINKEDIN = channelLike({ platform: "linkedin", name: "Acme Inc" });
const BLUESKY = channelLike({ service: "direct", platform: "bluesky", name: "Bakery" });
const DISCORD = channelLike({ service: "direct", platform: "discord", name: "Acme #news" });

const ALICE: Person = {
  name: "Alice Rossi",
  texts: { x: "@alice", bluesky: "@alice.bsky.social" },
};

const button = (name: string | RegExp) => screen.findByRole("button", { name });
const textbox = () => screen.findByRole<HTMLTextAreaElement>("textbox", { name: "Text" });
const field = (name: string) => screen.getByLabelText<HTMLInputElement>(name);
const suggested = () =>
  screen
    .queryAllByRole("listbox", { name: "People to tag" })
    .flatMap((list) => within(list).getAllByRole("option"))
    .map(({ textContent }) => textContent);
/** Whom Enter would choose, as the text field says it. */
const highlighted = async () => {
  const id = (await textbox()).getAttribute("aria-activedescendant");
  const option = id ? document.getElementById(id) : null;
  expect(screen.queryByRole("option", { selected: true })).toBe(option);
  return option?.textContent;
};

/** Lets a script change the field that has the focus, as in a browser. jsdom has no such command. */
function allowCommands() {
  const execCommand = (_command: string, _: boolean, text: string) => {
    const { activeElement } = document;
    if (activeElement instanceof HTMLTextAreaElement) {
      activeElement.setRangeText(
        text,
        activeElement.selectionStart,
        activeElement.selectionEnd,
        "end",
      );
      fireEvent.input(activeElement);
    }
  };
  Object.assign(document, { execCommand });
}

function show(path: string) {
  history.replaceState(null, "", path);
  render(<App />);
}

/** Opens a post that the server has, for some channels. */
async function open(text: string, ...channels: Channel[]) {
  const id = newId();
  await savePost(db, id, [], [{ id: newId(), text, media_ids: [] }]);
  const ids: string[] = [];
  for (const channel of channels) {
    ids.push(await receive("channel", channel));
    await addChannel(db, id, ids.at(-1) ?? "", {});
  }
  await sendAll();
  show(`/drafts/${id}`);
  await screen.findByRole("heading", { level: 1 });
  return { id, channels: ids };
}

async function changes<T extends Mutation>(type: T["type"]) {
  const entries = await db.outbox.toArray();
  return entries.flatMap(({ change }) => (change.type === type ? [change as T] : []));
}

/** The server has published the post on a channel as `text`, or is about to. */
async function deliver(post: string, channel = "", text: string, more: Partial<Delivery>) {
  const id = (await storedPost(post))?.segments[0]?.id ?? "";
  const content = { segments: [{ id, text, media: [] }], settings: {} };
  await act(() => receive("delivery", deliveryLike({ post, channel, content, ...more })));
}

test("suggests people while their name is written, and puts the chosen one into the text", async () => {
  await receive("person", ALICE);
  for (const name of ["Alina", "Bob", "Carla", "Dora", "Emil", "Fritz"]) {
    await receive("person", { name, texts: {} });
  }
  const { id } = await open("Hi ");
  await userEvent.type(await textbox(), "@");
  expect(suggested()).toEqual(["Alice Rossi", "Alina", "Bob", "Carla", "Dora", "Emil"]);
  await userEvent.keyboard("al");
  expect(suggested()).toEqual(["Alice Rossi", "Alina"]);
  screen.getByText("2 people to tag. Choose with the arrow keys and Enter.");
  await userEvent.keyboard("{Escape}");
  expect(suggested()).toEqual([]);
  await userEvent.keyboard("i{ArrowDown}{Enter}");

  const text = await textbox();
  expect(text.value).toBe("Hi @{Alice Rossi}");
  expect(document.activeElement).toBe(text);
  expect(suggested()).toEqual([]);
  await userEvent.keyboard("!{Enter}@x");
  expect(suggested()).toEqual([]);
  await vi.waitFor(async () =>
    expect((await storedPost(id))?.segments[0]?.text).toBe("Hi @{Alice Rossi}!\n@x"),
  );
});

test("suggests people in a text that has no spaces", async () => {
  await receive("person", ALICE);
  await open("感谢");
  await userEvent.type(await textbox(), "@");
  await userEvent.click(screen.getByRole("option", { name: "Alice Rossi" }));
  expect((await textbox()).value).toBe("感谢@{Alice Rossi}");
});

test("the arrow keys go through the people, and the focus stays in the text", async () => {
  for (const name of ["Alice", "Alina", "Bob"]) {
    await receive("person", { name, texts: {} });
  }
  await open("Hi ");
  const text = await textbox();
  await userEvent.type(text, "@");
  expect(await highlighted()).toBeUndefined();
  for (const [key, name] of [
    ["ArrowUp", "Bob"],
    ["ArrowDown", "Alice"],
    ["ArrowDown", "Alina"],
    ["ArrowUp", "Alice"],
    ["ArrowUp", "Bob"],
  ]) {
    await userEvent.keyboard(`{${key}}`);
    expect(await highlighted()).toBe(name);
    expect(document.activeElement).toBe(text);
  }
  // With other people in the list, the user has to choose again.
  await userEvent.keyboard("al");
  expect(suggested()).toEqual(["Alice", "Alina"]);
  expect(await highlighted()).toBeUndefined();
  await userEvent.keyboard("{ArrowDown}{ArrowDown}");
  // Another device adds somebody before them.
  await act(() => receive("person", { name: "Alba", texts: {} }));
  await vi.waitFor(() => expect(suggested()).toEqual(["Alba", "Alice", "Alina"]));
  expect(await highlighted()).toBe("Alina");
  await userEvent.tab();
  expect(text.value).toBe("Hi @{Alina}");
  expect(document.activeElement).toBe(text);
});

test("who does not want to tag somebody can go on writing", async () => {
  await receive("person", ALICE);
  await open("Hi ");
  const text = await textbox();
  await userEvent.type(text, "@alice{Enter}@al");
  expect(text.value).toBe("Hi @alice\n@al");
  expect(suggested()).toEqual(["Alice Rossi"]);
  await userEvent.tab();
  expect(text.value).toBe("Hi @alice\n@al");
  expect(document.activeElement).not.toBe(text);
  expect(suggested()).toEqual([]);
});

test("keys that mean something else do not choose anybody", async () => {
  await receive("person", ALICE);
  await open("Hi ");
  const text = await textbox();
  await userEvent.type(text, "@al{ArrowDown}");
  expect(await highlighted()).toBe("Alice Rossi");
  // The first one ends a word of an input method. The browser gets all of them.
  for (const more of [{ isComposing: true }, { ctrlKey: true }, { metaKey: true }]) {
    expect(fireEvent.keyDown(text, { key: "Enter", ...more })).toBe(true);
    expect(fireEvent.keyDown(text, { key: "ArrowDown", ...more })).toBe(true);
  }
  expect(await highlighted()).toBe("Alice Rossi");
  expect(text.value).toBe("Hi @al");
  await userEvent.keyboard("{Shift>}{Enter}{/Shift}");
  expect(text.value).toBe("Hi @al\n");
});

test("the shortcut for another post of the thread does not choose anybody", async () => {
  await receive("person", ALICE);
  await open("Hi ");
  const text = await textbox();
  await userEvent.type(text, "@al{ArrowDown}");
  expect(await highlighted()).toBe("Alice Rossi");
  await userEvent.keyboard("{Control>}{Shift>}{Enter}{/Shift}{/Control}");
  expect(text.value).toBe("Hi @al");
  expect(document.activeElement).toBe(field("Text of post 2"));
  expect(suggested()).toEqual([]);
});

test("the cursor can pass a name without a stop", async () => {
  await receive("person", ALICE);
  await open("@alice");
  const text = await textbox();
  act(() => text.focus());
  text.setSelectionRange(6, 6);
  await userEvent.keyboard("{ArrowLeft}{ArrowLeft}");
  expect(text.selectionStart).toBe("@ali".length);
  expect(suggested()).toEqual([]);
  expect(fireEvent.keyDown(text, { key: "ArrowDown" })).toBe(true);
  // But it can be changed there.
  await userEvent.keyboard("{Backspace}");
  expect(suggested()).toEqual(["Alice Rossi"]);
});

test("somebody who is added later is offered for the name that was just typed", async () => {
  await open("Hi");
  await userEvent.type(await textbox(), " @zoe");
  expect(suggested()).toEqual([]);
  await act(() => receive("person", { name: "Zoe", texts: {} }));
  await vi.waitFor(() => expect(suggested()).toEqual(["Zoe"]));
});

test("somebody who is added later is not offered where the cursor was", async () => {
  await open("Hi");
  const text = await textbox();
  await userEvent.type(text, " @zoe");
  await userEvent.keyboard("{Home}");
  await act(() => receive("person", { name: "Zoe", texts: {} }));
  await button("Tag somebody");
  expect(suggested()).toEqual([]);
  expect(fireEvent.keyDown(text, { key: "ArrowDown" })).toBe(true);
});

test("a change on another device does not offer the wrong people", async () => {
  allowCommands();
  await receive("person", ALICE);
  await receive("person", { name: "Bob", texts: {} });
  const { id } = await open("@bo\nend");
  const text = await textbox();
  const change = async (to: string) => {
    const segments = (await storedPost(id))?.segments ?? [];
    const changed = segments.map((segment) => ({ ...segment, text: to }));
    await act(() => savePost(db, id, segments, changed));
    await vi.waitFor(() => expect(text.value).toBe(to));
  };
  act(() => text.focus());
  text.setSelectionRange(2, 2);
  // For a moment, the cursor is at the end, after this name.
  await change("@bo\nend @al");
  expect(text.selectionStart).toBe(2);
  expect(suggested()).toEqual([]);

  text.setSelectionRange(3, 3);
  fireEvent.click(text);
  expect(suggested()).toEqual(["Bob"]);
  await change("@al\nend @al");
  expect(suggested()).toEqual([]);
});

test("a button writes the @ where the cursor is", async () => {
  await receive("person", ALICE);
  await open("Hi and bye");
  const text = await textbox();
  await userEvent.click(text);
  text.setSelectionRange(2, 2);
  await userEvent.click(await button("Tag somebody"));
  expect(text.value).toBe("Hi @ and bye");
  await userEvent.click(screen.getByRole("option", { name: "Alice Rossi" }));
  expect(text.value).toBe("Hi @{Alice Rossi} and bye");
  expect(text.selectionStart).toBe("Hi @{Alice Rossi}".length);
  await userEvent.click(document.body);
  await userEvent.click(await button("Tag somebody"));
  expect(text.value).toBe("Hi @{Alice Rossi} @ and bye");
  expect(suggested()).toEqual(["Alice Rossi"]);
  await userEvent.click(document.body);
  expect(suggested()).toEqual([]);
});

test("a button that is pressed again shows the people again, and writes no other @", async () => {
  await receive("person", ALICE);
  await open("Hi");
  const text = await textbox();
  const tag = await button("Tag somebody");
  await userEvent.click(tag);
  await userEvent.click(tag);
  await userEvent.click(document.body);
  expect(suggested()).toEqual([]);
  await userEvent.click(tag);
  expect(text.value).toBe("Hi @");
  expect(document.activeElement).toBe(text);
  await userEvent.click(screen.getByRole("option", { name: "Alice Rossi" }));
  expect(text.value).toBe("Hi @{Alice Rossi}");
  // That one is done.
  await userEvent.click(tag);
  expect(text.value).toBe("Hi @{Alice Rossi} @");
  // A name that the user has started can also be a handle.
  await userEvent.keyboard("al");
  await userEvent.click(tag);
  expect(text.value).toBe("Hi @{Alice Rossi} @al @");
});

test("a button writes the @ at the end if the user was not in the text yet", async () => {
  await receive("person", ALICE);
  await open("Hi and bye");
  const text = await textbox();
  // Browsers start there, but not jsdom.
  text.setSelectionRange(0, 0);
  // A script that puts the edit of an AI into it is not the user.
  allowCommands();
  act(() => changeField(text, "Hi and good bye"));
  await userEvent.click(await button("Tag somebody"));
  expect(text.value).toBe("Hi and good bye @");
  // In a browser, React then learns only from the next key where the cursor is.
  fireEvent.focusIn(text);
  await userEvent.keyboard("{Escape}");
  expect(suggested()).toEqual([]);
});

test("without an address book, the button leads to the form that adds somebody", async () => {
  await receive("channel", X);
  await open("Hello");
  await userEvent.click(await screen.findByRole("link", { name: "Tag somebody" }));
  await screen.findByRole("heading", { level: 1, name: "Settings: General" });
  await vi.waitFor(() => expect(document.activeElement).toBe(field("Name")));
  await userEvent.keyboard("Alice Rossi");
  await userEvent.type(field("X"), "@alice{Enter}");
  await screen.findByText("@alice on X");
  expect(document.activeElement).toBe(await button("Add person"));
});

test("that form stays in view when what is above it arrives later", async () => {
  /** What happens when the size of the page changes, which it never does in jsdom. */
  const watching = new Map<object, () => void>();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe: (element: Element) => void;
      disconnect = () => watching.delete(this);
      constructor(onResize: () => void) {
        this.observe = (element) => element === document.body && watching.set(this, onResize);
      }
    },
  );
  const grow = () => {
    for (const onResize of watching.values()) {
      onResize();
    }
  };
  show("/settings/general#address-book");
  await vi.waitFor(() => expect(document.activeElement).toBe(field("Name")));
  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  grow();
  expect(scroll.mock.contexts).toEqual([field("Name")]);
  // Whoever scrolls away stays there.
  fireEvent.wheel(document.body);
  grow();
  expect(scroll).toHaveBeenCalledTimes(1);
});

test("says who the networks get, and counts and publishes that", async () => {
  await receive("person", ALICE);
  const { channels } = await open("Hi @{alice rossi}", X, BLUESKY, LINKEDIN);
  const [x, bluesky, linkedin] = channels;
  await vi.waitFor(() =>
    expect(document.querySelector(".people-in-text")?.textContent).toBe(
      "@{Alice Rossi}: @alice.bsky.social on Bluesky, “Alice Rossi” on LinkedIn, @alice on X",
    ),
  );
  await userEvent.click(await screen.findByRole("tab", { name: /^X/ }));
  expect(document.querySelector(".people-in-text")?.textContent).toBe(
    "@{Alice Rossi}: @alice on X",
  );
  await screen.findByText("9 / 280");

  await userEvent.click(await button("Publish now on 3 channels"));
  await screen.findByRole("heading", { level: 1, name: "Post" });
  const [publish] = await changes<Publish & { id: string }>("publish");
  const sent = publish?.deliveries.map(({ channel, segments }) => [channel, segments[0]?.text]);
  const written = publish?.deliveries.map(({ texts_with_names }) => texts_with_names);
  expect(written).toEqual(channels.map(() => ["Hi @{alice rossi}"]));
  expect(Object.fromEntries(sent ?? [])).toEqual({
    [x ?? ""]: "Hi @alice",
    [bluesky ?? ""]: "Hi @alice.bsky.social",
    [linkedin ?? ""]: "Hi Alice Rossi",
  });
});

test("a post that was refused can be copied as the user wrote it", async () => {
  // It also puts a clipboard into the browser.
  const user = userEvent.setup();
  await receive("person", ALICE);
  await open("Hi @{Alice Rossi}", X);
  await user.click(await button("Publish now on X"));
  await screen.findByRole("heading", { level: 1, name: "Post" });
  const results = (await takeBatch(db, 100)).map(({ id }) => ({ id, error: "It is too late." }));
  await act(() => finishPush(db, { results, rows: [] }));
  await screen.findByText("A post was not published as you asked");
  await user.click(await button("Copy text"));
  expect(await navigator.clipboard.readText()).toBe("Hi @{Alice Rossi}");
});

test("marks what is too long in the text of the user, and says who is missing", async () => {
  await receive("person", ALICE);
  await open(`@{Alice Rossi} and @{Bob} ${"a".repeat(270)}`, X);
  await screen.findByText(/too many for X$/);
  // 280 characters after "@alice and @{Bob} ".
  expect(document.querySelector(".overflow mark")?.textContent).toBe("a".repeat(8));
  const problem = "Nobody in your address book is called “Bob”";
  await screen.findByText(new RegExp(problem));
  await userEvent.click(await button("Publish now on X"));
  expect(await changes("publish")).toEqual([]);

  await act(() => receive("person", { name: "Bob", texts: {} }));
  await vi.waitFor(() => expect(screen.queryByText(new RegExp(problem))).toBeNull());
});

test("a name that nobody has does not keep code from going out", async () => {
  await open("Try git reset --hard @{upstream}", X);
  await screen.findByText(/“upstream”, so @\{upstream\} goes out as it is/);
  await userEvent.click(await button("Publish now on X"));
  await screen.findByRole("heading", { level: 1, name: "Post" });
  const [publish] = await changes<Publish & { id: string }>("publish");
  expect(publish?.deliveries[0]?.segments[0]?.text).toBe("Try git reset --hard @{upstream}");
  expect(publish?.deliveries[0]).not.toHaveProperty("texts_with_names");
});

test("a published post is not changed when somebody gets another handle", async () => {
  const alice = await receive("person", ALICE);
  const { id, channels } = await open("Hi @{Alice Rossi}", X);
  const texts_with_names = ["Hi @{Alice Rossi}"];
  const out = { state: "published", published_at: now(), texts_with_names } as const;
  await deliver(id, channels[0], "Hi @alice", out);
  await screen.findByRole("region", { name: "Text for X (Acme)" });
  const isQuiet = () => {
    screen.getByText("Hi @alice");
    expect(screen.queryByText(/changed after this/)).toBeNull();
    expect(screen.queryByText("Hi @{Alice Rossi}")).toBeNull();
  };
  isQuiet();
  await act(() => receive("person", { ...ALICE, texts: { x: "@rossi" } }, alice));
  await vi.waitFor(async () => expect((await loadPeople())[0]?.texts).toEqual({ x: "@rossi" }));
  isQuiet();
});

test("says so when somebody gets another handle before the post is out", async () => {
  const alice = await receive("person", ALICE);
  const { id, channels } = await open("Hi @{Alice Rossi}", X);
  const texts_with_names = ["Hi @{Alice Rossi}"];
  await deliver(id, channels[0], "Hi @alice", { due_at: now() + 7200, texts_with_names });
  await screen.findByRole("region", { name: "Text for X (Acme)" });
  expect(screen.queryByText(/changed after this/)).toBeNull();
  await act(() => receive("person", { ...ALICE, texts: { x: "@rossi" } }, alice));
  await screen.findByText(
    "The draft or the address book was changed after this. The changes do not go out.",
  );
  screen.getByText("Hi @alice");
});

test("shows what is not in a published post, although the names could stand for anything", async () => {
  await receive("person", ALICE);
  const { id, channels } = await open("Hi @{Alice Rossi}", X);
  const post = (await storedPost(id)) as Post;
  const copies = [{ id: newId(), of: post.segments[0]?.id ?? "", text: "@{Alice Rossi}" }];
  await act(() => receive("post", { ...post, copies }, id));
  await deliver(id, channels[0], "Hi @alice and @bob, join us", {
    state: "published",
    published_at: now(),
    texts_with_names: ["Hi @{Alice Rossi} and @{Bob}, join us"],
  });
  await screen.findByText(/^The draft or the address book was changed after this/);
  const draft = screen.getByRole("region", { name: "The draft now, for X (Acme)" });
  within(draft).getByText("Hi @{Alice Rossi}");
  const copy = screen.getByRole("complementary", { name: "Other version" });
  within(copy).getByText("@{Alice Rossi}");
});

test("a copy has the names, and not what went out", async () => {
  await receive("person", ALICE);
  const { id, channels } = await open("One", X);
  const post = (await storedPost(id)) as Post;
  const names = "Hi @{Alice Rossi}";
  const segments = [...post.segments, { id: newId(), text: names, media_ids: [] }];
  await act(() => receive("post", { ...post, segments }, id));
  const sent = ["One", "Hi @alice"].map((text) => ({ id: newId(), text, media: [] }));
  const stopped = deliveryLike({
    post: id,
    channel: channels[0],
    state: "published",
    published_at: now(),
    parts: ["1"],
    error: "It stopped.",
    content: { segments: sent, settings: {} },
    texts_with_names: ["One", names],
  });
  await act(() => receive("delivery", stopped));
  for (const [button, ...texts] of [
    ["Duplicate", "One", names],
    ["Copy missing posts to a new draft", names],
  ]) {
    await userEvent.click(await screen.findByRole("button", { name: button }));
    await screen.findByRole("heading", { level: 1, name: "Draft" });
    const fields = await screen.findAllByRole<HTMLTextAreaElement>("textbox", { name: /^Text/ });
    expect(fields.map(({ value }) => value)).toEqual(texts);
    await act(() => history.back());
  }
});

test("the address book can be edited in the settings", async () => {
  const alice = await receive("person", { name: "Alice", texts: { x: "@alice", vk: "Ali" } });
  for (const channel of [X, LINKEDIN, { ...LINKEDIN, platform: "linkedin-page" }, DISCORD]) {
    await receive("channel", channel);
  }
  await receive("channel", { ...BLUESKY, state: "gone" });
  show("/settings/general");
  await screen.findByText("“Ali” on VK, @alice on X");

  await userEvent.click(await button("Edit Alice"));
  expect(document.activeElement).toBe(field("Name"));
  const form = field("Name").closest("form") as HTMLFormElement;
  const labels = [...form.querySelectorAll("label")].map(({ textContent }) => textContent);
  expect(labels).toEqual(["Name", "Discord", "LinkedIn", "VK", "X"]);
  within(form).getByText("Such as @alice");
  expect(within(form).queryByText(/keep the old name/)).toBeNull();
  await userEvent.type(field("Name"), " Rossi");
  within(form).getByText("Drafts that have @{Alice} keep the old name. Change it there too.");
  await userEvent.type(field("LinkedIn"), " Alice from Acme ");
  await userEvent.clear(field("VK"));
  await userEvent.click(await button("Save"));
  await screen.findByText("“Alice from Acme” on LinkedIn, @alice on X");
  expect(document.activeElement).toBe(await button("Edit Alice Rossi"));
  // Another device can have changed the handle on X in the meantime.
  expect(await changes<SavePerson & { id: string }>("save_person")).toMatchObject([
    { person: alice, name: "Alice Rossi", texts: { linkedin: "Alice from Acme", vk: null } },
  ]);
  expect((await changes<SavePerson & { id: string }>("save_person"))[0]?.texts).not.toHaveProperty(
    "x",
  );

  await userEvent.click(await button("Remove Alice Rossi"));
  await vi.waitFor(() => expect(screen.queryByRole("button", { name: /Alice Rossi/ })).toBeNull());
  await userEvent.click(await button("Undo"));
  await screen.findByText("“Alice from Acme” on LinkedIn, @alice on X");
});

test("an empty field shows the name, which goes out there and is not stored", async () => {
  for (const channel of [X, LINKEDIN]) {
    await receive("channel", channel);
  }
  show("/settings/general");
  await userEvent.click(await button("Add person"));
  const shown = () => ["X", "LinkedIn"].map((name) => field(name).placeholder);
  expect(shown()).toEqual(["", ""]);
  await userEvent.type(field("Name"), " ");
  expect(shown()).toEqual(["", ""]);
  await userEvent.type(field("Name"), "Alice");
  expect(shown()).toEqual(["Alice", "Alice"]);
  await userEvent.type(field("Name"), " R.");
  expect(shown()).toEqual(["Alice R.", "Alice R."]);
  await userEvent.type(field("X"), "@alice");
  await userEvent.click(await button("Save"));
  await screen.findByText("@alice on X");
  expect(await changes("save_person")).toMatchObject([
    { name: "Alice R.", texts: { x: "@alice" }, is_new: true },
  ]);
  expect((await loadPeople())[0]?.texts).toEqual({ x: "@alice" });
});

test("shows what was not saved because another device added the same name", async () => {
  show("/settings/general");
  await userEvent.click(await button("Add person"));
  await userEvent.type(field("Name"), "Bob{Enter}");
  await screen.findByRole("button", { name: "Edit Bob" });
  const [change] = await takeBatch(db, 1);
  const error = "There is already somebody called “Bob” in your address book.";
  const row: WireRow = { entity: "person", id: newId(), seq: 1, data: { name: "Bob", texts: {} } };
  const refused = { results: [{ id: change?.id ?? "", error }], rows: [row] };
  await act(() => finishPush(db, refused));
  await screen.findByText(error);
  screen.getByText("Somebody in the address book was not saved");
});

test("refuses a name that is taken or that cannot be in a text", async () => {
  await receive("person", ALICE);
  show("/settings/general");
  await userEvent.click(await button("Add person"));
  screen.getByText(/^Connect an account first/);
  for (const [name, problem] of [
    [" ", "Write their name."],
    ["{Bob}", /^A name starts with a letter or a digit/],
    ["alice ROSSI ", "There is already somebody called “alice ROSSI” in your address book."],
  ] as const) {
    await userEvent.clear(field("Name"));
    // It reads "{{" as "{".
    await userEvent.type(field("Name"), `${name.replaceAll("{", "{{")}{Enter}`);
    await screen.findByText(problem);
    expect(document.activeElement).toBe(field("Name"));
  }
  expect(await changes("save_person")).toEqual([]);
  await userEvent.clear(field("Name"));
  await userEvent.type(field("Name"), "Bob{Enter}");
  await vi.waitFor(async () => expect(await loadPeople()).toHaveLength(2));
  await screen.findByRole("button", { name: "Edit Bob" });
});
