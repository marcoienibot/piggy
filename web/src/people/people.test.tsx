import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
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
afterEach(closeBrowser);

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
    .queryAllByRole("list", { name: "People to tag" })
    .flatMap((list) => within(list).getAllByRole("button"))
    .map(({ textContent }) => textContent);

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
  screen.getByText("2 people to tag. Press Tab to choose.");
  // Enter is still a new line, and Escape only closes the list.
  await userEvent.keyboard("{Escape}");
  expect(suggested()).toEqual([]);
  await userEvent.keyboard("i");
  await userEvent.tab();
  await userEvent.keyboard("{Enter}");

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

test("a button writes the @ where the cursor is", async () => {
  await receive("person", ALICE);
  await open("Hi and bye");
  const text = await textbox();
  await userEvent.click(text);
  text.setSelectionRange(2, 2);
  await userEvent.click(await button("Tag somebody"));
  expect(text.value).toBe("Hi @ and bye");
  await userEvent.click(await button("Alice Rossi"));
  expect(text.value).toBe("Hi @{Alice Rossi} and bye");
  expect(text.selectionStart).toBe("Hi @{Alice Rossi}".length);
  await userEvent.click(document.body);
  await userEvent.click(await button("Tag somebody"));
  expect(text.value).toBe("Hi @{Alice Rossi} @ and bye");
  expect(suggested()).toEqual(["Alice Rossi"]);
  await userEvent.click(document.body);
  expect(suggested()).toEqual([]);
});

test("a button writes the @ at the end if the user was not in the text yet", async () => {
  await receive("person", ALICE);
  await open("Hi and bye");
  // Browsers start there, but not jsdom.
  (await textbox()).setSelectionRange(0, 0);
  await userEvent.click(await button("Tag somebody"));
  expect((await textbox()).value).toBe("Hi and bye @");
});

test("without an address book, the button leads to the form that adds somebody", async () => {
  await receive("channel", X);
  await open("Hello");
  await userEvent.click(await screen.findByRole("link", { name: "Tag somebody" }));
  await screen.findByRole("heading", { level: 1, name: "Settings" });
  await vi.waitFor(() => expect(document.activeElement).toBe(field("Name")));
  await userEvent.keyboard("Alice Rossi");
  await userEvent.type(field("X"), "@alice{Enter}");
  await screen.findByText("@alice on X");
  expect(document.activeElement).toBe(await button("Add somebody"));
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
    ["Copy the missing posts to a new draft", names],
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
  show("/settings");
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

test("shows what was not saved because another device added the same name", async () => {
  show("/settings");
  await userEvent.click(await button("Add somebody"));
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
  show("/settings");
  await userEvent.click(await button("Add somebody"));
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
