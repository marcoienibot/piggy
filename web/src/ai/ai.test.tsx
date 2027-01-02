import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { App } from "../App";
import { channelLike, deliveryLike, receive, sendAll, storedPost } from "../publish/testing";
import {
  AI_SETTINGS,
  type Channel,
  db,
  getRow,
  type Media,
  type Post,
  type Segment,
  type Variant,
  view,
} from "../sync/db";
import { newId } from "../sync/ids";
import { addChannel, inOrder, saveAiAction, saveAiSettings, savePost } from "../sync/mutations";
import { finishPull } from "../sync/outbox";
import {
  closeBrowser,
  fetchMock,
  openBrowser,
  rememberSignedIn,
  session,
  storedImage,
} from "../testing";
import { AiWork, useTextsForAi, useWork } from "./AiWork";
import type { EditRequest, Status } from "./server";

const CLAUDE = {
  name: "Claude",
  is_installed: true,
  problem: null,
  models: [
    { id: "claude/opus", name: "Opus" },
    { id: "claude/sonnet", name: "Sonnet" },
  ],
};
const NO_CODEX = { name: "Codex", is_installed: false, problem: "Install it.", models: [] };
const READY: Status = { providers: [CLAUDE, NO_CODEX], automatic: "claude/sonnet" };
const SIGNED_OUT: Status = {
  providers: [{ ...CLAUDE, models: [], problem: "Claude is signed out." }, NO_CODEX],
  automatic: null,
};

/** An AI run, as the server sees it. */
class Run {
  readonly request: EditRequest;
  readonly signal: AbortSignal;
  readonly response: Response;
  #events!: ReadableStreamDefaultController<Uint8Array>;

  constructor(init: RequestInit) {
    this.request = JSON.parse(String(init.body));
    this.signal = init.signal as AbortSignal;
    const events = new ReadableStream<Uint8Array>({
      start: (controller) => {
        this.#events = controller;
        this.signal.addEventListener("abort", () => controller.error(this.signal.reason));
      },
    });
    this.response = new Response(events, { headers: { "Content-Type": "text/event-stream" } });
    this.send({ state: "running" });
  }

  send(progress: object) {
    this.#events.enqueue(new TextEncoder().encode(`data: ${JSON.stringify(progress)}\n\n`));
  }

  end(progress: object) {
    this.send(progress);
    this.#events.close();
  }

  done(text: string) {
    this.end({ state: "done", text });
  }
}

let status: Status | Promise<Status>;
let runs: Run[];
let isOffline: boolean;
/** The images for which the AI was asked to write a text. */
let described: string[];
/** What the server answers then. */
let answer: () => Promise<Response>;

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  [status, runs, isOffline, described] = [READY, [], false, []];
  answer = async () => new Response(null, { status: 204 });
  fetchMock.mockImplementation(async (path, init) => {
    if (isOffline) {
      throw new TypeError("Failed to fetch");
    }
    switch (path) {
      case "/api/ai":
        return Response.json(await status);
      case "/api/ai/edit": {
        const run = new Run(init);
        runs.push(run);
        return run.response;
      }
      case "/api/ai/alt-text":
        described.push(JSON.parse(String(init.body)).media);
        return answer();
      default:
        return session("signed_in");
    }
  });
});
afterEach(closeBrowser);

const segment = (text: string): Segment => ({ id: newId(), text, media_ids: [] });

/** Opens a draft and returns its text field. */
async function open(...segments: Segment[]) {
  const id = newId();
  await savePost(db, id, [], segments);
  history.replaceState(null, "", `/drafts/${id}`);
  render(<App />);
  const heading = await screen.findByRole("heading", { level: 1, name: "Draft" });
  // Otherwise it could take the focus away from a field later.
  await vi.waitFor(() => expect(document.activeElement).toBe(heading));
  return id;
}

const button = (name: string | RegExp) => screen.getByRole("button", { name });
const press = async (name: string | RegExp) =>
  userEvent.click(await screen.findByRole("button", { name }));
const field = () => screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Text" });
const model = () => screen.getByRole<HTMLSelectElement>("combobox", { name: "Model for this run" });

/** Presses a button with the keyboard. Right after the mouse was in the menu, it could not press what was below that. */
async function enter(name: string, index = 0) {
  const buttons = await screen.findAllByRole("button", { name });
  buttons[index]?.focus();
  await userEvent.keyboard("{Enter}");
}

/** Opens the menu of a post. */
async function openMenu(index?: number) {
  await enter("AI", index);
  return screen.getByRole("dialog", { name: "AI" });
}

/** Starts a run from the menu of a post and returns it. */
async function start(name = "Fix grammar", index?: number) {
  await openMenu(index);
  return started(name);
}

/** Starts a run with a button that can be seen, and returns it. */
async function started(name: string) {
  const count = runs.length;
  await enter(name);
  return vi.waitFor(() => {
    const run = runs[count];
    if (!run) {
      throw new Error("The run did not start.");
    }
    return run;
  });
}

/** Waits until something is said to screen readers too. */
const announced = (text: string | RegExp) =>
  vi.waitFor(() => {
    const said = screen.getAllByRole("status").map(({ textContent }) => textContent);
    expect(said).toContainEqual(typeof text === "string" ? text : expect.stringMatching(text));
  });

/** The text of the only post, as it is stored. */
const stored = (id: string, text: string) =>
  vi.waitFor(async () =>
    expect(view(await getRow(db, "post", id))?.segments.map(({ text }) => text)).toEqual([text]),
  );

test("suggests edits that are accepted or rejected one by one", async () => {
  const id = await open(segment("Teh cat sat on teh mat, happyly"));
  const run = await start();
  expect(run.request).toMatchObject({ post: "Teh cat sat on teh mat, happyly", model: "" });
  await announced("Fix grammar: the AI is working…");
  run.done("The cat sat on the mat, happily");

  await announced("The AI suggested 3 edits.");
  await announced("Edit 1 of 3: Replace “Teh” with “The”");
  // Nothing changes before the user says so.
  expect(field().value).toBe("Teh cat sat on teh mat, happyly");
  await press("Accept");
  expect(field().value).toBe("The cat sat on teh mat, happyly");
  // The same button decides about the next edit.
  expect(document.activeElement).toBe(button("Accept"));
  await announced("Edit 1 of 2: Replace “teh” with “the”");
  await press("Next edit");
  await announced("Edit 2 of 2: Replace “happyly” with “happily”");
  await press("Previous edit");
  await press("Reject");
  await press("Accept");

  await announced("2 edits accepted.");
  await stored(id, "The cat sat on teh mat, happily");
  await press("Undo");
  await stored(id, "Teh cat sat on teh mat, happyly");
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "AI" }));
});

test("accepts or rejects everything at once", async () => {
  const id = await open(segment("Teh cat sat on teh mat"));
  (await start()).done("The cat sat on the mat");
  await press("Reject all");
  await announced("Nothing was changed.");
  await stored(id, "Teh cat sat on teh mat");
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();

  (await start()).done("The cat sat on the mat");
  await press("Accept all");
  await announced("2 edits accepted.");
  await stored(id, "The cat sat on the mat");
});

test("never overwrites what was written while the AI was working or during the review", async () => {
  const id = await open(segment("Teh cat sat on teh mat"));
  const run = await start();
  await userEvent.type(field(), " today");
  run.done("The cat sat on the mat");
  await announced("Edit 1 of 2: Replace “Teh” with “The”");
  // The user goes on writing, so the focus stays.
  expect(document.activeElement).toBe(field());

  await userEvent.type(field(), "A big cat", { initialSelectionStart: 0, initialSelectionEnd: 7 });
  await announced("Edit 1 of 1: Replace “teh” with “the”");
  await press("Accept");
  await stored(id, "A big cat sat on the mat today");

  await userEvent.type(field(), "!");
  await press("Undo");
  await stored(id, "A big cat sat on teh mat today!");
});

test("the same edit stays selected when another one is gone", async () => {
  const id = await open(segment("Teh cat sat on teh mat, happyly"));
  (await start()).done("The cat sat on the mat, happily");
  await press("Next edit");
  await announced("Edit 2 of 3: Replace “teh” with “the”");
  const change = (text: string) =>
    userEvent.type(field(), text, { initialSelectionStart: 0, initialSelectionEnd: 3 });
  await change("One");
  await announced("Edit 1 of 2: Replace “teh” with “the”");
  await press("Accept");
  await press("Reject");
  await stored(id, "One cat sat on the mat, happyly");
});

test("an undo leaves newer words alone", async () => {
  const id = await open(segment("Teh cat sat on teh mat"));
  (await start()).done("The cat sat on the mat");
  await press("Accept all");
  await userEvent.type(field(), "One", { initialSelectionStart: 0, initialSelectionEnd: 3 });
  await announced("2 edits accepted.");
  await press("Undo");
  await announced("The old text is back, except where you changed it since.");
  await stored(id, "One cat sat on teh mat");
});

test("an undo does not change the same words in another line", async () => {
  const id = await open(segment("Teh list:\nCall @ann on Monday.\nCall @bob."));
  (await start()).done("The list:\nCall @bob on Monday.\nCall @bob.");
  await press("Accept all");
  // The user deletes the second line, and goes on writing.
  const line = { initialSelectionStart: 10, initialSelectionEnd: 31 };
  await userEvent.type(field(), "{Delete}", line);
  await userEvent.type(field(), " Thanks!");
  await press("Undo");
  await announced("The old text is back, except where you changed it since.");
  await stored(id, "Teh list:\nCall @bob. Thanks!");
});

test("an undo finds its words after everything that happened during the review", async () => {
  const id = await open(segment("I dont know teh cat"));
  (await start()).done("I don't know the big cat");
  await press("Next edit");
  await press("Accept");
  await userEvent.type(field(), "Hm. ", { initialSelectionStart: 0, initialSelectionEnd: 0 });
  await press("Accept");
  await stored(id, "Hm. I don't know the big cat");
  await press("Undo");
  await stored(id, "Hm. I dont know teh cat");
  await announced("The old text is back.");
});

test("a suggestion does not move to another line while the AI works", async () => {
  await open(segment("Teh list:\nCall @ann on Monday.\nCall @ann on Tuesday."));
  const run = await start();
  const line = { initialSelectionStart: 10, initialSelectionEnd: 31 };
  await userEvent.type(field(), "{Delete}", line);
  await userEvent.type(field(), " Thanks!");
  run.done("The list:\nCall @bob on Monday.\nCall @ann on Tuesday.");
  await announced("Edit 1 of 1: Replace “Teh” with “The”");
});

test("an undo that is not possible any more is not offered", async () => {
  await open(segment("One\nTwo"));
  (await start()).done("One");
  await press("Accept");
  await screen.findByRole("button", { name: "Undo" });
  await userEvent.type(field(), "New", { initialSelectionStart: 0, initialSelectionEnd: 3 });
  await announced("1 edit accepted.");
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
});

test("a moved space can be seen", async () => {
  await open(segment("It is out .Get it"));
  (await start()).done("It is out. Get it");
  await announced("Edit 1 of 1: Replace “[space].” with “.[space]”");
  screen.getByText("␣.");
  screen.getByText(".␣");
  await press("Reject");
  await userEvent.clear(field());
  await userEvent.type(field(), "One\n Two");
  (await start()).done("One \nTwo");
  await announced(
    /^Edit 1 of 1: Replace “\[line break\] ?\[space\]” with “\[space\] ?\[line break\]”/,
  );
});

test("a space that is added or removed can be seen, but not the one after the edit", async () => {
  await open(segment("Open everyday from 7"));
  (await start()).done("Open every day from 7");
  await announced("Edit 1 of 1: Replace “everyday” with “every[space]day”");
  screen.getByText("everyday");
  screen.getByText("every␣day");
  await press("Reject");
  await userEvent.clear(field());
  await userEvent.type(field(), "Open  at 7");
  (await start()).done("Open at 7");
  await announced("Edit 1 of 1: Replace 2 spaces with a space");
  screen.getByText("␣␣");
});

test("a different kind of space can be seen", async () => {
  await open(segment("Only 5 left"));
  (await start()).done("Only 5\u202fleft");
  await announced("Edit 1 of 1: Replace “5[space]left” with “5⍽left”");
});

test("a tab does not look like another special space", async () => {
  await open(segment("Event\tTime"));
  (await start()).done("Event\u00a0Time");
  await announced("Edit 1 of 1: Replace “⇥” with “⍽”");
});

test("line breaks are said too", async () => {
  await open(segment("One\nTwo"));
  (await start()).done("One\n\n\nTwo");
  await announced("Edit 1 of 1: Add 2 line breaks after “One”");
  await press("Reject");
  (await start()).done("One: Two");
  await announced("Edit 1 of 1: Replace a line break with “:”");
  await press("Reject");
  (await start()).done("One\nTwo\nThree");
  await announced("Edit 1 of 1: Add “[line break] Three” after “Two”");
  await press("Reject");
  (await start()).done("One");
  await announced("Edit 1 of 1: Remove “[line break] Two”");
  await press("Reject");
  await userEvent.clear(field());
  await userEvent.type(field(), "Hello world");
  (await start()).done("Hello,\nworld");
  await announced("Edit 1 of 1: Replace a space with “, [line break]”");
});

test("says so when the user changed all the words that the AI wanted to change", async () => {
  await open(segment("Teh"));
  (await start()).done("The");
  await announced("Edit 1 of 1: Replace “Teh” with “The”");
  await userEvent.type(field(), "Ten", { initialSelectionStart: 0, initialSelectionEnd: 3 });
  await screen.findByText(/no suggestion is left/);
  await press("Close");
  await announced("Nothing was changed.");
  expect(field().value).toBe("Ten");
});

test("warns when an edit changes a link", async () => {
  await open(segment("Teh link: https://example.com/a"));
  (await start()).done("The link: https://example.com/b");
  await announced(
    "The AI suggested 2 edits. It suggested changing a link, a mention or a hashtag.",
  );
  // Because of "Accept all".
  await announced(/^Edit 1 of 2: Replace “Teh” with “The”Another edit changes a link/);
  // A tap on an edit selects it.
  await userEvent.click(screen.getByText("https://example.com/b"));
  await announced(/^Edit 2 of 2.*This changes a link/);
  await press("Reject");
  await announced("Edit 1 of 1: Replace “Teh” with “The”");
});

test("a run can wait, be canceled, and find nothing", async () => {
  await open(segment("Hello"));
  const run = await start();
  run.send({ state: "queued" });
  await announced("Fix grammar: waiting for its turn…");
  await press("Cancel");
  await announced("Canceled.");
  expect(run.signal.aborted).toBe(true);

  (await start("Simplify")).done("Hello");
  await announced("Simplify: the AI found nothing to change.");
});

test("leaving the draft cancels the run", async () => {
  await open(segment("Hello"));
  const run = await start();
  await userEvent.click(screen.getByRole("link", { name: "Drafts" }));
  await vi.waitFor(() => expect(run.signal.aborted).toBe(true));
});

test("explains a failure, and tries again with the text as it is then", async () => {
  await open(segment("Hello"));
  await openMenu();
  fireEvent.change(model(), { target: { value: "claude/opus" } });
  const run = await started("Fix grammar");
  expect(run.request.model).toBe("claude/opus");
  run.end({ state: "failed", problem: "The usage limit of your Claude plan is reached." });
  await announced("The usage limit of your Claude plan is reached.");
  await userEvent.type(field(), "!");
  const again = await started("Try again");
  expect(again.request).toMatchObject({ post: "Hello!", model: "claude/opus" });

  // The connection breaks.
  again.end({ state: "running" });
  await announced(/^Cannot reach Piggy/);
  await press("Dismiss");
  expect(document.activeElement).toBe(button("AI"));
  // The other model was for that run only.
  expect((await start()).request.model).toBe("");
});

test("uses the model of the settings, also when the server does not know it yet", async () => {
  isOffline = true;
  await saveAiSettings(db, { model: "claude/opus" });
  isOffline = false;
  await open(segment("Hello"));
  expect((await start()).request.model).toBe("claude/opus");
});

test("uses the instruction, the model and the order that the user chose", async () => {
  const own = newId();
  await saveAiAction(db, own, {
    label: "Shout",
    prompt: "Louder",
    model: "claude/opus",
    position: 0,
  });
  await open(segment("Hello"));
  const names = within(await openMenu())
    .getAllByRole("button")
    .map(({ textContent }) => textContent);
  expect(names).toEqual(["Shout", "Fix grammar", "Simplify", "Shorten to fit", "Make it punchier"]);
  const run = await started("Shout");
  expect(run.request).toMatchObject({ instruction: "Louder", model: "claude/opus" });
});

test("a button that was removed does not come back without its instruction", async () => {
  // What is left when it was renamed offline at the same time.
  await saveAiAction(db, newId(), { label: "Shout" });
  await open(segment("Hello"));
  await openMenu();
  button("Fix grammar");
  expect(screen.queryByRole("button", { name: "Shout" })).toBeNull();
});

test("the keyboard brings the whole button into view", async () => {
  await open(segment("Hello"));
  await openMenu();
  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  act(() => button("Fix grammar").focus());
  await userEvent.tab();
  expect(document.activeElement).toBe(button("Simplify"));
  expect(scroll.mock.contexts.at(-1)).toBe(document.activeElement);
  expect(scroll).toHaveBeenLastCalledWith({ block: "nearest", inline: "nearest" });
});

test("choosing what the AI does closes the menu, and leads to what comes of it", async () => {
  await open(segment("Hello"));
  const run = await start("Simplify");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "AI" }));
  await announced("Simplify: the AI is working…");
  // The button keeps its place until the user has decided.
  expect(button("AI").matches(":disabled")).toBe(true);
  run.done("Hi");
  await press("Accept");
  expect(button("AI").matches(":disabled")).toBe(false);
});

test("a press outside of the menu closes it, and forgets its model", async () => {
  await open(segment("Hello"));
  const menu = await openMenu();
  await userEvent.selectOptions(model(), "claude/opus");
  await userEvent.click(screen.getByText("Model for this run"));
  expect(menu.matches("[open]")).toBe(true);
  // For the browser, what is around it is the dialog itself.
  await userEvent.click(menu);
  expect(menu.matches("[open]")).toBe(false);
  expect(document.activeElement).toBe(button("AI"));
  await openMenu();
  expect(model().value).toBe("");
});

test("the menu goes away with what can be chosen", async () => {
  const id = await open(segment("Hello"));
  await openMenu();
  // On another device.
  await setText(id, "");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(button("AI").matches(":disabled")).toBe(true);
  await setText(id, "Hello");
  await openMenu();
  for (const number of [1, 2, 3, 4]) {
    await act(() =>
      saveAiAction(db, `00000000-0000-7000-8000-00000000000${number}`, { removed: true }),
    );
  }
  await vi.waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(screen.queryByRole("button", { name: "AI" })).toBeNull();
});

// Firefox says 1 for both taps of a finger.
test.each([2, 1])("a second click (%i) does nothing in the menu that opened", async (detail) => {
  await open(segment("Hello"));
  fireEvent.click(await screen.findByRole("button", { name: "AI" }), { detail: 1 });
  const menu = screen.getByRole("dialog");
  // Around it, and on what it has.
  for (const element of [menu, button("Simplify")]) {
    expect(fireEvent.click(element, { detail })).toBe(false);
  }
  expect(menu.matches("[open]")).toBe(true);
  expect(runs).toEqual([]);
});

test.each([2, 1])("a second click (%i) presses nothing that was below the menu", async (detail) => {
  await open(segment("Hello"));
  await openMenu();
  fireEvent.click(button("Fix grammar"), { detail: 1 });
  const add = button("Add to thread");
  // A list of the browser opens before the click.
  expect(fireEvent.mouseDown(add, { detail })).toBe(false);
  expect(fireEvent.click(add, { detail })).toBe(false);
  await announced("Fix grammar: the AI is working…");
  expect(screen.queryByRole("region", { name: "Post 2 of 2" })).toBeNull();
  // A press that comes later is meant.
  const { timeStamp } = new Event("click");
  vi.spyOn(Event.prototype, "timeStamp", "get").mockReturnValue(timeStamp + 300);
  fireEvent.click(add, { detail: 1 });
  screen.getByRole("region", { name: "Post 2 of 2" });
});

test("the menu closes when another tab moves its post", async () => {
  const first = segment("One");
  const second = segment("Two");
  const id = await open(first, second);
  const menu = await openMenu(0);
  // In a browser, the dialog is out of the page for a moment. It stays open, but it is not a modal one any more.
  vi.spyOn(menu, "matches").mockImplementation(
    (selectors) => selectors !== ":modal" && Element.prototype.matches.call(menu, selectors),
  );
  await act(() => savePost(db, id, [first, second], [second, first]));
  await vi.waitFor(() => expect(menu.matches("[open]")).toBe(false));
  expect(document.activeElement).toBe(screen.getAllByRole("button", { name: "AI" })[1]);
});

test("has no buttons that cannot work", async () => {
  await open(segment(""));
  const ai = await screen.findByRole<HTMLButtonElement>("button", { name: "AI" });
  expect(ai.disabled).toBe(true);
  await userEvent.type(field(), "Hello");
  expect(ai.disabled).toBe(false);

  // The owner signs out of the provider on the server.
  status = SIGNED_OUT;
  (await start()).end({ state: "failed", problem: "Claude is signed out." });
  const notice = await screen.findByText(/The AI cannot be used now/);
  expect(notice.querySelector("a")?.getAttribute("href")).toBe("/settings/general");
  await press("Dismiss");
  expect(screen.queryByRole("button", { name: "AI" })).toBeNull();
});

test("nobody hears of the AI in a draft if the server has none", async () => {
  status = {
    providers: [{ ...CLAUDE, is_installed: false, models: [] }, NO_CODEX],
    automatic: null,
  };
  await open(segment("Hello"));
  await vi.waitFor(async () => expect(await db.meta.get("ai")).toBeDefined());
  expect(screen.queryByText(/AI/)).toBeNull();
});

test("says that the AI needs the server when offline", async () => {
  isOffline = true;
  await open(segment("Hello"));
  await screen.findByText(/The AI needs the server/);
  expect(screen.queryByRole("button", { name: "AI" })).toBeNull();
});

/** Opens a draft with an image that is on the server. */
async function openWithImage(media: Media) {
  const image = newId();
  const one = { ...segment("Look"), media_ids: [image] };
  const id = await open(one);
  const receive = async (media: Media, seq: number) => {
    const rows = [{ entity: "media" as const, id: image, seq, data: media }];
    await act(() => finishPull(db, { since: seq - 1 }, { rows, seq }));
  };
  await receive(media, 1);
  await screen.findByRole("textbox", { name: "Alt text" });
  return { id, image, receive };
}

test("shows that the AI writes an alt text, and marks it", async () => {
  const { image, receive } = await openWithImage({ ...storedImage(), alt_source: "pending" });
  await announced("The AI is writing an alt text…");
  await receive({ ...storedImage("A cat", "ai") }, 2);
  await screen.findByDisplayValue("A cat");
  await announced(/^Written by AI/);
  await press("Write again");
  expect(described).toEqual([image]);
  // The button goes away while the AI works.
  await receive({ ...storedImage("A cat", "ai"), alt_source: "pending" }, 3);
  await announced(/^The AI is writing an alt text… Written by AI/);
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "AI alt text" }));
  await receive({ ...storedImage("A cat", "ai") }, 4);

  // It is the user's as soon as they change it.
  await userEvent.type(screen.getByRole("textbox", { name: "Alt text" }), "!");
  await vi.waitFor(() => expect(screen.queryByText(/^Written by AI/)).toBeNull());
  expect(screen.queryByRole("button", { name: /^Write/ })).toBeNull();
  expect(view(await getRow(db, "media", image))).toMatchObject({
    alt_text: "A cat!",
    alt_source: "user",
  });
});

test("the AI can write a text again only when the server knows that the user cleared it", async () => {
  const { receive } = await openWithImage(storedImage("My cat"));
  await userEvent.clear(screen.getByRole("textbox", { name: "Alt text" }));
  await vi.waitFor(async () => expect(await db.outbox.count()).toBe(2));
  expect(screen.queryByRole("button", { name: /^Write/ })).toBeNull();
  await db.outbox.clear();
  await receive(storedImage(), 2);
  await screen.findByRole("button", { name: "Write with AI" });
});

test("a text of the AI stays marked if it could not write another one", async () => {
  await openWithImage({ ...storedImage("A cat", "ai"), alt_problem: "Claude is signed out." });
  await announced(/^Claude is signed out. Written by AI/);
});

test("says why the AI wrote no alt text, and lets it try again", async () => {
  const problem = "The usage limit of your Claude plan is reached.";
  await openWithImage({ ...storedImage(), alt_problem: problem });
  await announced(problem);
  await press("Write with AI");
  expect(described).toHaveLength(1);
});

test("an error is over when the text arrives anyway", async () => {
  const { receive } = await openWithImage(storedImage());
  answer = async () => {
    throw new TypeError("Failed to fetch");
  };
  await press("Write with AI");
  await announced(/^Cannot reach Piggy/);
  await receive(storedImage("A cat", "ai"), 2);
  await announced(/^Written by AI/);

  // Also if the error comes later than the text.
  let lose = (_: Error) => {};
  answer = () => new Promise((_, reject) => (lose = reject));
  await press("Write again");
  // It can even be the same text.
  await receive({ ...storedImage("A cat", "ai"), alt_source: "pending" }, 3);
  await receive(storedImage("A cat", "ai"), 4);
  await act(async () => lose(new TypeError("Failed to fetch")));
  await screen.findByRole("button", { name: "Write again" });
  await announced(/^Written by AI/);
});

const X = channelLike({ name: "Pigs" });
const LINKEDIN = channelLike({ platform: "linkedin" });

/** Opens a post that the server has, for some channels. */
async function openFor(channels: Channel[], ...segments: Segment[]) {
  const id = newId();
  await savePost(db, id, [], segments);
  const ids: string[] = [];
  for (const channel of channels) {
    const added = await receive("channel", channel);
    await addChannel(db, id, added, {});
    ids.push(added);
  }
  await sendAll();
  history.replaceState(null, "", `/drafts/${id}`);
  render(<App />);
  await screen.findByRole("tab", { name: /^All/ });
  return { id, channels: ids };
}

const openTab = async (name: RegExp) => userEvent.click(await screen.findByRole("tab", { name }));
const own = (...segments: Segment[]): Variant => ({ segments, settings: {}, reminder: null });

/** The shared text, and the own ones of the channels. */
async function textsOf(id: string) {
  const post = await storedPost(id);
  const texts = (segments?: Segment[] | null) => segments?.map(({ text }) => text).join();
  const variants = Object.entries(post?.variants ?? {});
  return {
    all: texts(post?.segments),
    ...Object.fromEntries(variants.map(([channel, { segments }]) => [channel, texts(segments)])),
  };
}

test("edits the text of the open tab and no other one", async () => {
  const { id, channels } = await openFor([X, LINKEDIN], segment("Teh cat sat on teh mat"));
  const [x = ""] = channels;
  const all = "Teh cat sat on teh mat";
  const expectTexts = (texts: object) =>
    vi.waitFor(async () => expect(await textsOf(id)).toEqual(texts));

  // It still has the shared text.
  await openTab(/^X/);
  (await start()).done("The cat sat on the mat");
  await announced("The AI suggested 2 edits.");
  await expectTexts({ all });
  await press("Accept");
  await expectTexts({ all, [x]: "The cat sat on teh mat" });
  // The review goes on, although the channel has a text of its own now.
  await screen.findByText(/^This text is only for X/);
  await announced("Edit 1 of 1: Replace “teh” with “the”");
  await press("Accept");
  await expectTexts({ all, [x]: "The cat sat on the mat" });
  await press("Undo");
  await expectTexts({ all, [x]: all });

  const run = await start("Simplify");
  expect(run.request.post).toBe(all);
  run.done("A cat sat on teh mat");
  await press("Accept");
  await expectTexts({ all, [x]: "A cat sat on teh mat" });

  await openTab(/^All/);
  (await start()).done("The cat sat on the mat");
  await press("Accept all");
  await expectTexts({ all: "The cat sat on the mat", [x]: "A cat sat on teh mat" });
});

test("the AI button does not go away for a moment when another tab is opened", async () => {
  await openFor([X], segment("Hello"));
  await screen.findByRole("button", { name: "AI" });
  fireEvent.click(await screen.findByRole("tab", { name: /^X/ }));
  screen.getByRole("tab", { name: /^X/, selected: true });
  expect(button("AI")).toHaveProperty("disabled", false);
});

test("a run and its review go on while another tab is open", async () => {
  const before = "Teh cat sat on teh mat";
  const { id, channels } = await openFor([X, LINKEDIN], segment(before));
  const [x = ""] = channels;
  const run = await start();
  await openTab(/^X/);
  expect(run.signal.aborted).toBe(false);
  // The same text, but not the same one to edit.
  expect(screen.queryByText(/the AI is working/)).toBeNull();
  run.done("The cat sat on the mat");
  const other = await start("Simplify");
  other.done("Teh cat sat on a mat");
  await screen.findByText("Edit 1 of 1: Replace “teh” with “a”");

  await openTab(/^All/);
  await screen.findByText("Edit 1 of 2: Replace “Teh” with “The”");
  await openTab(/^X/);
  await press("Accept");
  await screen.findByText(/^This text is only for X/);
  await openTab(/^All/);
  await press("Accept all");
  await vi.waitFor(async () =>
    expect(await textsOf(id)).toEqual({
      all: "The cat sat on the mat",
      [x]: "Teh cat sat on a mat",
    }),
  );
  await openTab(/^X/);
  await screen.findByText("1 edit accepted.");
  await openTab(/^All/);
  await screen.findByText("2 edits accepted.");
  await press("Undo");
  await vi.waitFor(async () =>
    expect(await textsOf(id)).toEqual({ all: before, [x]: "Teh cat sat on a mat" }),
  );
});

/** Changes the text somewhere else. It can be the shared one while the tab of X is open, which shows it too. */
async function setText(id: string, text: string) {
  const segments = (await storedPost(id))?.segments ?? [];
  const changed = segments.map((segment) => ({ ...segment, text }));
  await act(() => savePost(db, id, segments, changed));
  await vi.waitFor(() => expect(field().value).toBe(text));
}

/** Nothing of the AI is left but this sentence, and the button for another run. */
async function expectDropped(what: string) {
  await announced(`The text is another one now, so ${what}.`);
  const ai = within(screen.getByRole("region", { name: "AI" }));
  for (const name of [/^Accept/, "Undo", "Cancel"]) {
    expect(ai.queryByRole("button", { name })).toBeNull();
  }
  expect((await screen.findByRole("button", { name: "AI" })).matches(":disabled")).toBe(false);
}

test("an undo is gone if the text changed while another tab was open", async () => {
  const before = "Teh list:\nCall @ann on Monday.\nCall @bob on Tuesday.";
  const { id } = await openFor([X], segment(before));
  (await start()).done("The list:\nCall @bob on Monday.\nCall @bob on Tuesday.");
  await press("Accept all");
  await screen.findByRole("button", { name: "Undo" });
  await openTab(/^X/);
  // Nobody can tell from the last one alone which of the two lines is gone.
  await setText(id, "The list:\nCall @bob on Tuesday.");
  await setText(id, "The list:\nCall @bob on Tuesday. Thanks!");
  await openTab(/^All/);
  await expectDropped("“Undo” is gone");
  expect(field().value).toBe("The list:\nCall @bob on Tuesday. Thanks!");
});

test("suggestions are gone if the text changed while another tab was open", async () => {
  const { id } = await openFor([X], segment("Teh cat"));
  const run = await start();
  await openTab(/^X/);
  run.done("The cat");
  await setText(id, "Teh cat!");
  await openTab(/^All/);
  await expectDropped("the suggestions are gone");
  // Now it is about the new text.
  (await start()).done("The cat!");
  await press("Accept");
  await stored(id, "The cat!");
});

test("a run stops if the text changed while another tab was open", async () => {
  const { id } = await openFor([X], segment("Teh cat"));
  const run = await start();
  await openTab(/^X/);
  await setText(id, "Teh cat!");
  expect(run.signal.aborted).toBe(false);
  await openTab(/^All/);
  await expectDropped("the AI stopped");
  expect(run.signal.aborted).toBe(true);
});

test("an undo in a channel does not change the shared text that it gets back", async () => {
  const { id } = await openFor([X], segment("Call @bob on Monday."));
  await openTab(/^X/);
  fireEvent.change(field(), { target: { value: "Call @ann on Tuesday." } });
  (await start()).done("Call @bob on Tuesday.");
  await press("Accept");
  await vi.waitFor(async () =>
    expect(Object.values(await textsOf(id))).toContain("Call @bob on Tuesday."),
  );
  await sendAll();
  await openTab(/^All/);
  const post = await storedPost(id);
  await act(() => receive("post", { ...(post as Post), variants: {} }, id));
  await openTab(/^X/);
  await expectDropped("“Undo” is gone");
  expect(field().value).toBe("Call @bob on Monday.");
});

test("an edit that is not stored yet when the user comes back to its tab is not lost", async () => {
  const { id } = await openFor([X], segment("Teh cat on teh mat"));
  (await start()).done("The cat on the mat");
  await announced("The AI suggested 2 edits.");
  let store = () => {};
  const slow = inOrder(() => new Promise<void>((resolve) => (store = resolve)));
  onTestFinished(() => store());
  await press("Accept");
  await openTab(/^X/);
  await openTab(/^All/);
  expect(field().value).toBe("The cat on teh mat");
  // The other suggestion is still about this text.
  await press("Accept");
  store();
  await slow;
  await stored(id, "The cat on the mat");
  expect(field().value).toBe("The cat on the mat");
});

const LIST = "The list:\nCall @bob on Monday.\nCall @bob on Tuesday.";
/** Two changes at once. It looks as if only the end of Monday had changed, and its line were still there. */
const SHORT_LIST = "The list:\nCall @bob on Tuesday. Thanks!";

test("suggestions do not follow what was written in another tab and is stored late", async () => {
  const { id } = await openFor([X], segment(LIST));
  await openTab(/^X/);
  (await start()).done(LIST.replace("@bob", "@ann"));
  await announced("The AI suggested 1 edit. It suggested changing a link, a mention or a hashtag.");
  await openTab(/^All/);
  let store = () => {};
  const slow = inOrder(() => new Promise<void>((resolve) => (store = resolve)));
  onTestFinished(() => store());
  fireEvent.change(field(), { target: { value: SHORT_LIST } });
  await openTab(/^X/);
  expect(field().value).toBe(LIST);
  await screen.findByRole("button", { name: "Accept" });
  store();
  await slow;
  await vi.waitFor(() => expect(field().value).toBe(SHORT_LIST));
  await expectDropped("the suggestions are gone");
  expect((await textsOf(id)).all).toBe(SHORT_LIST);
});

test("nothing of the AI follows what another device writes while its tab is open", async () => {
  const { id } = await openFor([X], segment(LIST));
  const post = (await storedPost(id)) as Post;
  const write = (text: string) => {
    const segments = post.segments.map((segment) => ({ ...segment, text }));
    return act(() => receive("post", { ...post, segments }, id));
  };
  (await start()).done(LIST.replace("@bob", "@ann"));
  (await screen.findByRole("button", { name: "Accept" })).focus();
  await write(SHORT_LIST);
  await expectDropped("the suggestions are gone");
  expect(field().value).toBe(SHORT_LIST);
  // The button that had it is gone.
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "AI" }));

  const run = await start();
  await write(LIST);
  await expectDropped("the AI stopped");
  expect(run.signal.aborted).toBe(true);

  (await start()).done(LIST.replace("@bob", "@ann"));
  await press("Accept");
  await vi.waitFor(async () => expect((await textsOf(id)).all).toContain("@ann"));
  await sendAll();
  await screen.findByRole("button", { name: "Undo" });
  await write(SHORT_LIST);
  await expectDropped("“Undo” is gone");
  expect(field().value).toBe(SHORT_LIST);
});

test("suggestions do not follow the other version that the user takes", async () => {
  const { id } = await openFor([X], segment(LIST));
  const post = (await storedPost(id)) as Post;
  const copies = [{ id: newId(), of: post.segments[0]?.id ?? "", text: SHORT_LIST }];
  await act(() => receive("post", { ...post, copies }, id));
  (await start()).done(LIST.replace("@bob", "@ann"));
  await screen.findByRole("button", { name: "Accept" });
  await press("Use this version");
  await expectDropped("the suggestions are gone");
  await stored(id, SHORT_LIST);
});

test("suggestions follow a name that the user chooses from the list", async () => {
  await receive("person", { name: "Alice Rossi", texts: {} });
  const { id } = await openFor([X], segment("Teh cat"));
  (await start()).done("The cat");
  await announced("The AI suggested 1 edit.");
  await userEvent.type(field(), " of @al");
  await userEvent.click(await screen.findByRole("option", { name: "Alice Rossi" }));
  expect(field().value).toBe("Teh cat of @{Alice Rossi}");
  await press("Accept");
  await stored(id, "The cat of @{Alice Rossi}");
});

test("the focus stays at the AI when a run ends that another tab has seen", async () => {
  await openFor([X], segment("Teh cat"));
  const run = await start();
  await openTab(/^X/);
  await openTab(/^All/);
  // The edits follow what the user writes from now on.
  await userEvent.type(field(), " today");
  (await screen.findByRole("button", { name: "Cancel" })).focus();
  run.done("The cat");
  await announced("The AI suggested 1 edit.");
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "AI" }));
});

test("the suggestions and the first edit come into view when the user waits for them", async () => {
  await open(segment("Teh cat"));
  const run = await start();
  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  run.done("The cat");
  await announced("The AI suggested 1 edit.");
  // The edit is the last one, so that it is in view also when there is no room for all of them.
  const parts = [".suggestions", ".edit.current"].map((part) => document.querySelector(part));
  expect(scroll.mock.contexts).toEqual(parts);
  expect(scroll.mock.calls).toEqual(parts.map(() => [{ block: "nearest" }]));
});

test("the next edit comes into view, but not all of them again, which could move the buttons", async () => {
  await open(segment("Teh cat sat on teh mat"));
  (await start()).done("The cat sat on the mat");
  await announced("The AI suggested 2 edits.");
  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  await press("Next edit");
  expect(scroll.mock.contexts).toContain(document.querySelector(".edit.current"));
  expect(scroll.mock.contexts).not.toContain(document.querySelector(".suggestions"));
});

test.each([
  ["writes", () => userEvent.type(field(), " today")],
  [
    "has scrolled to something else",
    async () => {
      const ai = screen.getByRole("region", { name: "AI" });
      vi.spyOn(ai, "getBoundingClientRect").mockReturnValue(new DOMRect(0, -101, 300, 100));
    },
  ],
])("the page stays where it is when the AI answers while the user %s", async (_, leave) => {
  await open(segment("Teh cat"));
  const run = await start();
  await leave();
  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  run.done("The cat");
  await announced("The AI suggested 1 edit.");
  expect(scroll).not.toHaveBeenCalled();
});

test("leaving the draft cancels the runs of all tabs", async () => {
  await openFor([X], segment("Hello"));
  await start();
  await openTab(/^X/);
  await start();
  expect(runs.map(({ signal }) => signal.aborted)).toEqual([false, false]);
  await userEvent.click(screen.getByRole("link", { name: "Drafts" }));
  await vi.waitFor(() => expect(runs.map(({ signal }) => signal.aborted)).toEqual([true, true]));
});

test("removing a post of a thread cancels its run, and no other one", async () => {
  await openFor([X], segment("Frist"), segment("Secnod"));
  await start("Fix grammar", 0);
  await start("Fix grammar", 1);
  await press("Remove post 2");
  await vi.waitFor(() => expect(runs.map(({ signal }) => signal.aborted)).toEqual([false, true]));
  runs[0]?.done("First");
  await announced("Edit 1 of 1: Replace “Frist” with “First”");
});

test("a run whose channel or post is gone does not hold up the next one", async () => {
  await openFor([X, LINKEDIN], segment("Frist"), segment("Secnod"));
  const fix = (index: number) => start("Fix grammar", index);
  const aborted = () => runs.map(({ signal }) => signal.aborted);
  await openTab(/^X/);
  await fix(0);
  await openTab(/^LinkedIn/);
  await fix(1);
  await fix(0);
  await openTab(/^All/);
  await press("Remove post 2");
  await vi.waitFor(() => expect(aborted()).toEqual([false, true, false]));
  await userEvent.click(screen.getByRole("checkbox", { name: /^X/ }));
  await vi.waitFor(() => expect(aborted()).toEqual([true, true, false]));
  // The channel comes back.
  await userEvent.click(screen.getByRole("checkbox", { name: /^X/ }));
  await openTab(/^X/);
  await announced("Canceled.");
  await start();
});

const onRender = vi.fn();

function Thread() {
  useTextsForAi(["a"]);
  onRender();
  return <StepButton />;
}

function StepButton() {
  const { step, setStep } = useWork("a");
  return (
    <button type="button" onClick={() => setStep({ name: "ready", message: "New" })}>
      {(step.name === "ready" && step.message) || "Old"}
    </button>
  );
}

test("a step of the AI does not render the whole thread again", async () => {
  render(
    <AiWork tab={null} hasText={() => true}>
      <Thread />
    </AiWork>,
  );
  onRender.mockClear();
  await press("Old");
  await screen.findByRole("button", { name: "New" });
  expect(onRender).not.toHaveBeenCalled();
});

test("an edit in one post of a thread leaves the others alone", async () => {
  const { id, channels } = await openFor([X, LINKEDIN], segment("Frist"), segment("Secnod"));
  await openTab(/^X/);
  const run = await start("Fix grammar", 1);
  expect(run.request).toMatchObject({ post: "Secnod", max_characters: 280 });
  run.done("Second");
  await press("Accept");
  await vi.waitFor(async () =>
    expect(await textsOf(id)).toEqual({
      all: "Frist,Secnod",
      [channels[0] ?? ""]: "Frist,Second",
    }),
  );
});

test("the suggestions for the first part stay when a text is split, and the others go", async () => {
  const [one, two] = [`Teh first. ${"a".repeat(200)}`, `Teh second. ${"b".repeat(200)}`];
  const { id } = await openFor([X], segment(`${one}\n\n${two}`));
  const run = await start();
  run.done(run.request.post.replaceAll("Teh", "The"));
  await screen.findByText(/^Edit 1 of 2/);
  await press("Split into posts");
  await screen.findByText(/^Edit 1 of 1/);
  await press("Accept");
  await vi.waitFor(async () =>
    expect((await textsOf(id)).all).toBe([one.replace("Teh", "The"), two].join()),
  );
});

test("asks for a text that fits where the open one goes", async () => {
  const { id, channels } = await openFor([X, LINKEDIN], segment("a".repeat(300)));
  const [x = ""] = channels;
  async function limit() {
    const run = await start("Shorten to fit");
    run.done(run.request.post);
    await announced("Shorten to fit: the AI found nothing to change.");
    return run.request.max_characters;
  }
  expect(await limit()).toBe(280);
  await openTab(/^LinkedIn/);
  expect(await limit()).toBe(3000);
  await openTab(/^X/);
  expect(await limit()).toBe(280);

  // The shared text is only for LinkedIn now.
  const post = await storedPost(id);
  if (post) {
    const variants = { [x]: own(segment("Short")) };
    await act(() => receive("post", { ...post, variants }, id));
  }
  await openTab(/^All/);
  expect(await limit()).toBe(3000);
});

test("a text gets as many characters as it can have with its links", async () => {
  // X counts every link as 23 characters.
  const link = `https://example.com/${"a".repeat(180)}`;
  await openFor([X], segment(`${"a".repeat(376)} ${link}`));
  const { request } = await start("Shorten to fit");
  expect(request.max_characters).toBe((280 * 577) / 400 - 0.9);
});

test("the strictest channel is the one where the smallest part of the text fits", async () => {
  // X counts a Chinese character as two. So there are more too many than for LinkedIn, but more of it fits.
  const x = channelLike({ service: "postiz", platform: "x", text_limit: 4_000 });
  await openFor([x, LINKEDIN], segment("a".repeat(3_200) + "中".repeat(1_100)));
  const { request } = await start("Shorten to fit");
  expect(request.max_characters).toBe(3_000);
});

test("a draft without channels has no limit", async () => {
  await open(segment("Hello"));
  expect((await start("Shorten to fit")).request.max_characters).toBeUndefined();
});

test("says so when the text is too long even with all edits", async () => {
  await openFor([X, LINKEDIN], segment(`One two ${"b".repeat(300)}`));
  (await start("Shorten to fit")).done(`One two ${"a".repeat(277)}`);
  await announced("The AI suggested 1 edit. With all edits, the text is 5 too long for X.");

  // The user makes room for it.
  const remove = async (count: number) => {
    const words = { initialSelectionStart: 0, initialSelectionEnd: count };
    await userEvent.type(field(), "{Delete}", words);
  };
  await remove(4);
  await screen.findByText("With all edits, the text is 1 too long for X.");
  await remove(4);
  await vi.waitFor(() => expect(screen.queryByText(/is 1 too long/)).toBeNull());
  await press("Accept");
  await vi.waitFor(() => expect(field().value).toBe("a".repeat(277)));
});

test("says so when the text gets too long because an edit was rejected", async () => {
  await openFor([X], segment(`Teh cat sat on ${"b".repeat(300)}`));
  (await start("Shorten to fit")).done(`The cat sat on ${"a".repeat(260)}`);
  await announced("The AI suggested 2 edits.");
  await press("Next edit");
  await press("Reject");
  await announced("With all edits, the text is 35 too long for X.");
});

async function openWithImageFor(channels: Channel[], media: Media) {
  const image = await receive("media", media);
  const opened = await openFor(channels, { ...segment("Look"), media_ids: [image] });
  await screen.findByRole("textbox", { name: "Alt text" });
  return { ...opened, image };
}

/** The alt texts that the server is asked to publish. */
async function sentAltTexts() {
  const entries = await db.outbox.toArray();
  return entries.flatMap(({ change }) =>
    change.type === "publish"
      ? change.deliveries.flatMap(({ segments }) =>
          segments.flatMap(({ media }) => media.map(({ alt_text }) => alt_text)),
        )
      : [],
  );
}

const HINT = /^The AI is still writing alt texts\./;

test("a post does not wait for an alt text, and says so", async () => {
  const { image } = await openWithImageFor([X], { ...storedImage(), alt_source: "pending" });
  await screen.findByText(HINT);
  await press("Publish now on X");
  await screen.findByText("Waiting to be sent");
  expect(await sentAltTexts()).toEqual([""]);

  // It arrives before the server knows that the post is on its way. The post goes out without it.
  await act(() => receive("media", storedImage("A cat", "ai"), image));
  await new Promise((done) => setTimeout(done, 50));
  expect(screen.queryByText("A cat")).toBeNull();
  expect(screen.queryByText(/changed/)).toBeNull();
});

test("the hint goes away when the alt text is there, and then it is published", async () => {
  const { image } = await openWithImageFor([X], { ...storedImage(), alt_source: "pending" });
  await screen.findByText(HINT);
  await act(() => receive("media", storedImage("A cat", "ai"), image));
  await screen.findByDisplayValue("A cat");
  expect(screen.queryByText(HINT)).toBeNull();
  await press("Publish now on X");
  await screen.findByText("Waiting to be sent");
  expect(await sentAltTexts()).toEqual(["A cat"]);
});

test("the hint is there before the server has the image, if the AI will describe it", async () => {
  await openFor([X], segment("Look"));
  const paste = (name: string, type: string) => {
    const files = [new File(["bytes"], name, { type })];
    fireEvent.paste(field(), { clipboardData: { files, types: ["Files"] } });
  };
  paste("pig.mp4", "video/mp4");
  await screen.findByText("Waiting to be uploaded");
  expect(screen.queryByText(HINT)).toBeNull();
  paste("pig.png", "image/png");
  await screen.findByText(HINT);
  const altText = await screen.findByRole("textbox", { name: "Alt text of image 2" });
  await userEvent.type(altText, "My cat");
  await vi.waitFor(() => expect(screen.queryByText(HINT)).toBeNull());
  await userEvent.clear(altText);
  await screen.findByText(HINT);
  await act(() => saveAiSettings(db, { describe_images: false }));
  await vi.waitFor(() => expect(screen.queryByText(HINT)).toBeNull());
});

test("an alt text that arrives in the moment of the tap has to be seen, and the page says why", async () => {
  const { image } = await openWithImageFor([X], { ...storedImage(), alt_source: "pending" });
  const publish = await screen.findByRole("button", { name: "Publish now on X" });
  await act(async () => {
    await receive("media", storedImage("A cat", "ai"), image);
    publish.click();
  });
  await screen.findByText(/^The AI has just written an alt text/);
  expect(await sentAltTexts()).toEqual([]);
  await press("Publish now on X");
  await screen.findByText("Waiting to be sent");
  expect(await sentAltTexts()).toEqual(["A cat"]);
});

test("a channel that comes later gets the alt text that arrived after the first one was out", async () => {
  const image = await receive("media", storedImage());
  const look = { ...segment("Look"), media_ids: [image] };
  const { id, channels } = await openFor([X, LINKEDIN], look);
  const media = [{ id: image, alt_text: "" }];
  const content = { segments: [{ id: look.id, text: "Look", media }], settings: {} };
  const out = { post: id, channel: channels[0], state: "published", content } as const;
  await act(() => receive("delivery", deliveryLike(out)));
  await act(() => receive("media", storedImage("A cat", "ai"), image));
  await screen.findByDisplayValue("A cat");
  await press("Publish now on LinkedIn");
  await screen.findByText("Waiting to be sent");
  expect(await sentAltTexts()).toEqual(["A cat"]);
});

test("an alt text of the AI in another tab has to be seen first, and the page says why", async () => {
  const { id, channels } = await openFor([X, LINKEDIN], segment("Look"));
  const image = await receive("media", { ...storedImage(), alt_source: "pending" });
  const post = await storedPost(id);
  if (post) {
    const variants = { [channels[0] ?? ""]: own({ ...segment("Look"), media_ids: [image] }) };
    await act(() => receive("post", { ...post, variants }, id));
  }
  await openTab(/^X/);
  await screen.findByRole("textbox", { name: "Alt text" });
  await openTab(/^All/);
  await act(() => receive("media", storedImage("A cat", "ai"), image));
  await press("Publish now on 2 channels");
  await screen.findByText(
    /^This was changed since you last looked at it, for example .* by the AI\./,
  );
  await screen.findByDisplayValue("A cat");
  expect(await sentAltTexts()).toEqual([]);
  await press("Publish now on 2 channels");
  await screen.findAllByText("Waiting to be sent");
  expect(await sentAltTexts()).toEqual(["A cat"]);
});

test("an alt text that the user wrote on another device stops the post", async () => {
  const { image } = await openWithImageFor([X], storedImage("A cat", "ai"));
  const publish = await screen.findByRole("button", { name: "Publish now on X" });
  await act(async () => {
    await receive("media", storedImage("My cat"), image);
    publish.click();
  });
  await screen.findByText(/^The post was changed just now/);
  expect(await sentAltTexts()).toEqual([]);
});

async function openSettings() {
  history.replaceState(null, "", "/settings/general");
  render(<App />);
  await screen.findByRole("heading", { name: "AI" });
}

const buttonNames = async () =>
  (await screen.findAllByRole("button", { name: /^Edit / })).map((button) =>
    button.getAttribute("aria-label")?.replace("Edit ", ""),
  );

test("the settings show what can be used, and what to do otherwise", async () => {
  await openSettings();
  await screen.findByText(/ready, with 2 models/);
  await screen.findByText(/Install it/);
  status = { ...READY, providers: [{ ...CLAUDE, models: CLAUDE.models.slice(0, 1) }, NO_CODEX] };
  await press("Check again");
  await screen.findByText(/ready, with 1 model$/);
  status = SIGNED_OUT;
  await press("Check again");
  await screen.findByText(/Claude is signed out/);
});

test("the button that checks again keeps the focus, and checks once at a time", async () => {
  await openSettings();
  const again = await screen.findByRole<HTMLButtonElement>("button", { name: "Check again" });
  const checks = () => fetchMock.mock.calls.filter(([path]) => path === "/api/ai").length;
  const before = checks();
  let finish = (_: Status) => {};
  status = new Promise((resolve) => {
    finish = resolve;
  });
  await userEvent.click(again);
  expect(again.textContent).toBe("Checking…");
  // A browser takes the focus away from a disabled button.
  expect(again.disabled).toBe(false);
  await userEvent.keyboard("{Enter}");
  expect(checks()).toBe(before + 1);
  finish(SIGNED_OUT);
  await screen.findByText(/Claude is signed out/);
  expect(document.activeElement).toBe(again);
});

test("says so when the server does not answer what can be used", async () => {
  status = {} as Status;
  await openSettings();
  await announced(/^Cannot reach Piggy/);
  status = READY;
  await press("Check again");
  await screen.findByText(/ready, with 2 models/);
  expect(screen.queryByText(/Cannot reach Piggy/)).toBeNull();
});

test("the model and the alt texts can be set", async () => {
  await openSettings();
  await screen.findByRole("option", { name: "Automatic (Claude Sonnet)" });
  await userEvent.selectOptions(screen.getByRole("combobox", { name: "Model" }), "claude/opus");
  await userEvent.click(screen.getByRole("checkbox", { name: /alt text/ }));
  await vi.waitFor(async () =>
    expect(view(await getRow(db, "ai_settings", AI_SETTINGS))).toEqual({
      model: "claude/opus",
      describe_images: false,
    }),
  );
});

test("a model that is gone is still shown as the chosen one", async () => {
  await saveAiSettings(db, { model: "codex/luna" });
  await openSettings();
  const select = await screen.findByRole<HTMLSelectElement>("combobox", { name: "Model" });
  expect(select.selectedOptions[0]?.textContent).toBe("codex/luna (not available now)");
});

test("saving a button changes only what the user edited", async () => {
  await openSettings();
  await press("Edit Simplify");
  // Another device changes the same button in the meantime.
  const id = "00000000-0000-7000-8000-000000000002";
  await act(() => saveAiAction(db, id, { prompt: "Newer", model: "claude/opus" }));
  await userEvent.type(screen.getByRole("textbox", { name: "Name" }), "!");
  await press("Save");
  await screen.findByText("Simplify!");
  expect(view(await getRow(db, "ai_action", id))).toEqual({
    label: "Simplify!",
    prompt: "Newer",
    model: "claude/opus",
  });
});

test("the page stays where it is when another device moves the AI buttons", async () => {
  await openSettings();
  const [first, second, ...others] = await buttonNames();
  act(() => screen.getByRole("textbox", { name: "Name of the agent" }).focus());
  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  await act(() => saveAiAction(db, "00000000-0000-7000-8000-000000000001", { position: 2.5 }));
  await vi.waitFor(async () => expect(await buttonNames()).toEqual([second, first, ...others]));
  expect(scroll).not.toHaveBeenCalled();
});

test("the AI buttons can be edited, moved, removed, added and reset", async () => {
  await openSettings();
  expect(await buttonNames()).toEqual([
    "Fix grammar",
    "Simplify",
    "Shorten to fit",
    "Make it punchier",
  ]);

  await press("Edit Simplify");
  const name = screen.getByRole("textbox", { name: "Name" });
  expect(document.activeElement).toBe(name);
  await userEvent.clear(name);
  await press("Save");
  await screen.findByText("A button needs a name and an instruction.");
  await userEvent.type(name, "Plain words");
  await press("Save");
  await screen.findByText("Plain words");
  expect(document.activeElement).toBe(button("Edit Plain words"));

  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  await press("Move Plain words up");
  await vi.waitFor(async () => expect((await buttonNames())[0]).toBe("Plain words"));
  // It cannot go up any further, so the focus goes to the other arrow.
  expect(document.activeElement).toBe(button("Move Plain words down"));
  expect(scroll.mock.contexts.at(-1)).toBe(document.activeElement);

  await press("Remove Make it punchier");
  // It was the last one, so the one before it gets the focus.
  expect(document.activeElement).toBe(button("Edit Shorten to fit"));
  await vi.waitFor(async () => expect(await buttonNames()).toHaveLength(3));
  await press("Undo");
  await vi.waitFor(async () => expect(await buttonNames()).toHaveLength(4));
  await press("Edit Shorten to fit");
  await press("Remove Make it punchier");
  // The one before it is a form at the moment.
  expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Name" }));
  await press("Undo");
  await screen.findByText("Make it punchier");
  await press("Cancel");

  await press("Add button");
  await userEvent.type(screen.getByRole("textbox", { name: "Name" }), "Shout");
  await userEvent.type(screen.getByRole("textbox", { name: /What the AI/ }), "Louder");
  await press("Save");
  await vi.waitFor(async () => expect((await buttonNames()).at(-1)).toBe("Shout"));

  // A button of the user comes back with everything it had.
  await press("Remove Shout");
  await vi.waitFor(async () => expect(await buttonNames()).toHaveLength(4));
  await press("Undo");
  await vi.waitFor(async () => expect((await buttonNames()).at(-1)).toBe("Shout"));

  const changed = ["Plain words", "Fix grammar", "Shorten to fit", "Make it punchier", "Shout"];
  expect(await buttonNames()).toEqual(changed);
  await press("Reset to defaults");
  expect(document.activeElement).toBe(button("Add button"));
  await vi.waitFor(async () =>
    expect(await buttonNames()).toEqual([
      "Fix grammar",
      "Simplify",
      "Shorten to fit",
      "Make it punchier",
    ]),
  );
  await press("Undo");
  expect(document.activeElement).toBe(button("Add button"));
  await vi.waitFor(async () => expect(await buttonNames()).toEqual(changed));
});
