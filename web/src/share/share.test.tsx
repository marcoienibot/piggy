import { Blob } from "node:buffer";
import { readFileSync } from "node:fs";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { isShare, keepShare } from "../../sw/share";
import { App } from "../App";
import { ACCEPTED_TYPES, MAX_TEXT } from "../drafts/limits";
import { db, type Row, rowsOf, view } from "../sync/db";
import { newId } from "../sync/ids";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";
import { takeShared, textOf } from "./draft";
import { readForm } from "./form";

const BOUNDARY = "----WebKitFormBoundaryPqkK0eQfrbAJMLQu";
const TYPE = `multipart/form-data; boundary=${BOUNDARY}`;
const PNG = { name: "pig.png", type: "image/png", content: "a pig" };
const PDF = { name: "menu.pdf", type: "application/pdf", content: "%PDF" };
const HEIC = { name: "a.heic", type: "image/heic", content: "x" };

interface Sent {
  name: string;
  type: string;
  content: BlobPart;
}

/** What Chrome sends for a share. */
function formOf(texts: Record<string, string>, files: Sent[] = []): Blob {
  const field = (name: string) => `--${BOUNDARY}\r\nContent-Disposition: form-data; name="${name}"`;
  return new Blob([
    ...Object.entries(texts).map(([name, text]) => `${field(name)}\r\n\r\n${text}\r\n`),
    ...files.flatMap(({ name, type, content }) => [
      `${field("files")}; filename="${name}"\r\nContent-Type: ${type}\r\n\r\n`,
      content as string,
      "\r\n",
    ]),
    `--${BOUNDARY}--\r\n`,
  ]);
}

/** What the service worker keeps, by its address, and the marks that somebody saw it. */
const kept = new Map<string, { body: Blob; type: string }>();
const waiting = () => [...kept.keys()].filter((address) => !address.endsWith("&seen"));
const put = vi.fn<(address: string, response: Response) => Promise<void>>();

/** Shares something while the app is closed, and returns the address that the service worker opens. */
async function share(texts: Record<string, string>, files?: Sent[]) {
  const request = new Request("http://localhost:3000/share", {
    method: "POST",
    headers: { "Content-Type": TYPE },
    body: await formOf(texts, files).arrayBuffer(),
  });
  const answer = await keepShare(request);
  expect(answer.status).toBe(303);
  const { pathname, search } = new URL(answer.headers.get("Location") ?? "");
  return pathname + search;
}

function open(address: string) {
  history.replaceState(null, "", address);
  return render(<App />);
}

/** Shares something while nobody is signed in, and closes the app when it asks for the password. */
async function shareSignedOut(...shared: Parameters<typeof share>) {
  localStorage.clear();
  fetchMock.mockImplementation(async () => session("signed_out"));
  open(await share(...shared));
  await screen.findByText("Sign in to get a draft with what was shared.");
  close();
}

/** Closes the app. The next time, somebody is signed in. */
function close() {
  cleanup();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
}

const pause = () => act(() => new Promise((resolve) => setTimeout(resolve, 50)));

beforeEach(async () => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
  // Those of jsdom do not know the files of Node, and cannot be stored.
  const OfPage = FormData;
  const form = await new Response(new URLSearchParams()).formData();
  class Form extends (form.constructor as typeof FormData) {
    constructor(form?: HTMLFormElement) {
      super();
      for (const [name, value] of form ? new OfPage(form) : []) {
        this.append(name, value);
      }
    }
  }
  vi.stubGlobal("FormData", Form);
  vi.stubGlobal("Blob", Blob);
  kept.clear();
  put.mockReset().mockImplementation(async (address, response) => {
    const type = response.headers.get("Content-Type") ?? "";
    kept.set(address, { body: (await response.blob()) as Blob, type });
  });
  const match = async (address: string) => {
    const found = kept.get(address);
    const headers = { "Content-Type": found?.type ?? "" };
    return found && new Response(found.body as BodyInit, { headers });
  };
  vi.stubGlobal("caches", {
    open: async () => ({
      put,
      match,
      keys: async () => [...kept.keys()].map((url) => ({ url })),
      delete: async (address: string) => kept.delete(address),
    }),
    match,
    has: async () => kept.size > 0,
    delete: async () => kept.clear(),
  });
});
afterEach(async () => {
  await closeBrowser();
  vi.unstubAllGlobals();
});

async function drafts() {
  const rows = (await rowsOf(db, "post").toArray()) as Row<"post">[];
  return rows.flatMap((row) => {
    const post = view(row);
    return post && !post.deleted_at ? [{ id: row.id, ...post }] : [];
  });
}

/** Takes a kept share like its page does. */
const take = (id: string) => takeShared(db, id, null, new AbortController().signal);

const textField = () => screen.findByRole<HTMLTextAreaElement>("textbox", { name: "Text" });
const heading = (name: string) => screen.findByRole("heading", { level: 1, name });

test("the share menu offers Piggy for exactly what it takes", () => {
  const manifest = JSON.parse(readFileSync("public/manifest.webmanifest", "utf8"));
  const { action, method, enctype, params } = manifest.share_target;
  expect(params.files).toEqual([{ name: "files", accept: ACCEPTED_TYPES }]);
  expect(enctype).toBe("multipart/form-data");

  const origin = "https://piggy.example";
  const url = new URL(action, origin).href;
  expect(isShare({ method, url }, origin)).toBe(true);
  expect(isShare({ method: "GET", url }, origin)).toBe(false);
  expect(isShare({ method, url: `${origin}/api/session` }, origin)).toBe(false);
  expect(isShare({ method, url }, "https://elsewhere.example")).toBe(false);
});

const LINK = "https://bakery.example/rye";
test.each([
  ["everything", { title: "Rye", text: "Look!", url: LINK }, `Rye\n\nLook!\n\n${LINK}`],
  ["the link in the text", { title: "Rye", text: LINK, url: "" }, `Rye\n\n${LINK}`],
  ["the link twice", { text: `Look: ${LINK}.`, url: LINK }, `Look: ${LINK}.`],
  ["the link with a slash more", { text: `${LINK}/`, url: LINK }, `${LINK}/`],
  ["the link with a slash less", { text: LINK, url: `${LINK}/` }, LINK],
  ["another link", { text: `${LINK}/recipe`, url: LINK }, `${LINK}/recipe\n\n${LINK}`],
  ["the title twice", { title: "Rye (new)", text: `Rye (new) - ${LINK}` }, `Rye (new) - ${LINK}`],
  ["the title in a line", { title: "Rye", text: `New:\nRye\n${LINK}` }, `New:\nRye\n${LINK}`],
  ["the title for the text", { title: "One\nTwo", text: "One\nTwo" }, "One\nTwo"],
  ["the title before a colon", { title: "Rye", text: `Rye: ${LINK}` }, `Rye: ${LINK}`],
  [
    "a title that ends the link",
    { title: "Bread", text: "https://en.wikipedia.org/wiki/Category:Bread" },
    "Bread\n\nhttps://en.wikipedia.org/wiki/Category:Bread",
  ],
  [
    "the link in another one",
    { text: `https://archive.example/${LINK}`, url: LINK },
    `https://archive.example/${LINK}\n\n${LINK}`,
  ],
  ["the link next to a word", { text: `Look:${LINK}`, url: LINK }, `Look:${LINK}`],
  [
    "a title that is a place in the link",
    { title: "Rye", url: `${LINK}#Rye` },
    `Rye\n\n${LINK}#Rye`,
  ],
  ["a part of a word", { title: "Cat", text: "Category: pets" }, "Cat\n\nCategory: pets"],
  [
    "a slash and a very long title",
    { title: "(x".repeat(50_000), text: "/" },
    `${"(x".repeat(50_000)}\n\n/`,
  ],
  ["the same three times", { title: LINK, text: LINK, url: LINK }, LINK],
  ["the line breaks of a form", { text: " One\r\nTwo\r\n" }, "One\nTwo"],
  ["nothing", { title: " ", text: "", url: "\n" }, ""],
])("makes one text of %s", (_, shared, text) => {
  expect(textOf(new URLSearchParams(shared))).toBe(text);
});

test("reads a form like the browser does", async () => {
  const text = `Grüezi 🐷\r\n--${BOUNDARY.slice(0, -1)}\r\n\r\nname="text"`;
  const bytes = new Uint8Array([0, 255, 13, 10, 13, 10, 45, 45, 200]);
  const form = await readForm(
    formOf({ text, url: "" }, [
      { name: "my %22best%22 Schwein ü.png", type: "image/PNG", content: bytes },
      { name: "", type: "application/octet-stream", content: "" },
      PNG,
    ]) as globalThis.Blob,
    TYPE,
  );
  expect([form.get("text"), form.get("url"), form.get("title")]).toEqual([text, "", null]);
  const files = form.getAll("files") as globalThis.File[];
  expect(files.map(({ name, type }) => [name, type])).toEqual([
    ['my "best" Schwein ü.png', "image/png"],
    ["pig.png", "image/png"],
  ]);
  expect(new Uint8Array((await files[0]?.arrayBuffer()) ?? [])).toEqual(bytes);
  expect(await files[1]?.text()).toBe("a pig");

  // For example from a website that only pretends to share something.
  for (const type of ["", "text/plain", "multipart/form-data; boundary=other"]) {
    expect([...(await readForm(formOf({ text }) as globalThis.Blob, type))]).toEqual([]);
  }
});

test("a form of another website cannot keep the browser busy", async () => {
  const start = performance.now();
  const many = new Blob([`--${BOUNDARY}\r\n\r\n\r\n`.repeat(300_000), formOf({ text: "Hi" })]);
  expect([...(await readForm(many as globalThis.Blob, TYPE))]).toEqual([]);
  const long = "(".repeat(1_000_000);
  expect(textOf(new URLSearchParams({ title: "()", text: `${long}x`, url: `${long}y` }))).toBe(
    `()\n\n${long}x\n\n${long}y`,
  );
  expect(performance.now() - start).toBeLessThan(4_000);
});

test.each([0, 1, 20, BOUNDARY.length + 3])(
  "finds the end of a file %d bytes before the end of what it reads at once",
  async (before) => {
    const start = formOf({}, [{ ...PNG, content: "" }]).size - `\r\n--${BOUNDARY}--\r\n`.length;
    // Without the line break that the reader puts before the form.
    const content = new Uint8Array(2 ** 22 - 2 - start - before);
    const form = await readForm(formOf({}, [{ ...PNG, content }, PNG]) as globalThis.Blob, TYPE);
    const files = form.getAll("files") as globalThis.File[];
    expect(files.map(({ size }) => size)).toEqual([content.length, 5]);
  },
);

test("opens what was shared as a new draft", async () => {
  await take((await share({ text: "Another" })).split("=")[1] ?? "");
  const address = await share({ title: "Rye", text: LINK, url: "" }, [PNG]);
  const length = history.length;
  open(address);

  expect((await textField()).value).toBe(`Rye\n\n${LINK}`);
  await screen.findByText("New draft with what was shared");
  const [, draft] = await drafts();
  expect(location.pathname).toBe(`/drafts/${draft?.id}`);
  // The way back does not lead to the share again.
  expect(history.length).toBe(length);
  const [media = ""] = draft?.segments[0]?.media_ids ?? [];
  const file = await db.blobs.get(media);
  expect([file?.name, await file?.blob.text()]).toEqual(["pig.png", "a pig"]);
  const changes = (await db.outbox.toArray()).map(({ change }) => change.type);
  // Only what makes drafts.
  expect(changes).toEqual(["save_post", "upload", "save_post"]);
  expect(kept.size).toBe(0);
});

test("a share waits until somebody signs in", async () => {
  localStorage.clear();
  fetchMock
    .mockResolvedValueOnce(session("signed_out"))
    .mockResolvedValueOnce(new Response(null, { status: 204 }));
  open(await share({ text: "Fresh rye" }));
  await heading("Sign in");
  await screen.findByText("Sign in to get a draft with what was shared.");
  expect(await drafts()).toEqual([]);

  await userEvent.type(screen.getByLabelText("Password"), "secret{Enter}");
  expect((await textField()).value).toBe("Fresh rye");
});

test("the next start makes drafts of all shares that were seen, and each says what it misses", async () => {
  await shareSignedOut({ text: "Old rye" }, [HEIC]);
  await shareSignedOut({ text: "Fresh rye" }, [PNG]);
  await shareSignedOut({}, [PDF]);
  expect(await drafts()).toEqual([]);
  open("/");
  // The newest one that fits into a draft.
  expect((await textField()).value).toBe("Fresh rye");
  await screen.findByText("2 new drafts with a part of what was shared");
  screen.getByText(/^Another share made no draft\. “menu.pdf” cannot be used/);
  expect(screen.queryByText(/a\.heic/)).toBeNull();
  const [old, ...others] = await drafts();
  expect(others.map(({ segments }) => segments[0]?.text)).toEqual(["Fresh rye"]);
  expect(kept.size).toBe(0);

  await userEvent.click(screen.getByRole("link", { name: "Drafts" }));
  await userEvent.click(await screen.findByRole("link", { name: /Old rye/ }));
  expect((await textField()).value).toBe("Old rye");
  expect(location.pathname).toBe(`/drafts/${old?.id}`);
  screen.getByText(/^“a\.heic” cannot be used/);

  // Only once: not with the way back, and not after a reload.
  act(() => history.back());
  await heading("Drafts");
  act(() => history.forward());
  await textField();
  expect(screen.queryByText(/a\.heic/)).toBeNull();
});

test("another website cannot make drafts that the user does not see", async () => {
  // Each one cancels the page of the one before. They cannot fill the disk, also if they arrive at the same time.
  const fast = await Promise.all([1, 2, 3, 4, 5].map((n) => share({ text: `Spam ${n}` })));
  expect(waiting()).toHaveLength(3);
  open("/");
  await heading("Drafts");
  await pause();
  expect(location.pathname).toBe("/drafts");
  expect(await drafts()).toEqual([]);

  // One of them shows, and is the only one that gets a draft.
  cleanup();
  open(fast.toSorted().at(-1) ?? "");
  expect((await textField()).value).toMatch(/^Spam/);
  await screen.findByText("New draft with what was shared");
  expect(await drafts()).toHaveLength(1);

  await share({ text: "Spam 6" });
  await share({ text: "Spam 7" });
  expect(waiting()).toHaveLength(3);
  cleanup();
  const now = vi.spyOn(Date, "now").mockReturnValue(Date.now() + 61 * 60_000);
  open("/");
  await heading("Drafts");
  await waitFor(() => expect(kept.size).toBe(0));
  now.mockRestore();
  expect(await drafts()).toHaveLength(1);
});

test("a share counts as seen on every page of the app, but not in the background", async () => {
  localStorage.clear();
  fetchMock.mockRejectedValue(new Error("Offline"));
  open(await share({ text: "Seen" }));
  await heading("Cannot reach Piggy");
  await waitFor(() => expect(kept.size).toBe(2));
  cleanup();

  const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  open(await share({ text: "Hidden" }));
  await heading("Cannot reach Piggy");
  await pause();
  cleanup();
  visibility.mockRestore();
  expect(waiting()).toHaveLength(2);

  close();
  open("/");
  expect((await textField()).value).toBe("Seen");
  expect(await drafts()).toHaveLength(1);
});

test("forgets a share that nobody picked up for a week", async () => {
  const day = 24 * 60 * 60_000;
  const now = vi.spyOn(Date, "now").mockReturnValue(Date.now() - 8 * day);
  await shareSignedOut({ text: "Old rye" });
  now.mockRestore();
  open("/");
  await heading("Drafts");
  await waitFor(() => expect(kept.size).toBe(0));
  expect(await drafts()).toEqual([]);
});

test("a page can be open for longer than a share waits", async () => {
  const address = await share({ text: "Old rye" });
  vi.spyOn(Date, "now").mockReturnValue(Date.now() + 8 * 24 * 60 * 60_000);
  open(address);
  expect((await textField()).value).toBe("Old rye");
});

test("a link starts a draft, and only text comes out of it", async () => {
  const text = "<b>Rye</b> @{Alice}";
  open(`/share?${new URLSearchParams({ text, url: LINK, channels: "all", at: "1" })}`);
  expect((await textField()).value).toBe(`${text}\n\n${LINK}`);
  const [draft] = await drafts();
  expect(draft).toMatchObject({ channels: [], variants: {} });
  expect(location.search).toBe("");
});

test("two windows make one draft", async () => {
  const id = (await share({ text: "Rye" }, [PNG])).split("=")[1] ?? "";
  const form = kept.get(waiting()[0] ?? "");
  const taken = await Promise.all([take(id), take(id)]);
  // The page was closed before it could forget the share.
  kept.set(`${location.origin}/share?id=${id}`, form as NonNullable<typeof form>);
  taken.push(await take(id), await take(id));
  expect(taken).toEqual(Array(4).fill([{ id, result: "draft", problem: "" }]));
  expect(await drafts()).toHaveLength(1);
  expect(await db.blobs.count()).toBe(1);
});

test("a link makes one draft, also if its page is built again", async () => {
  const add = db.outbox.add.bind(db.outbox);
  vi.spyOn(db.outbox, "add").mockImplementationOnce((entry) => {
    // The server says in this moment that nobody is signed in any more.
    cleanup();
    return add(entry);
  });
  open("/share?text=Rye");
  await vi.waitFor(async () => expect(await drafts()).toHaveLength(1));
  expect(location.pathname).toBe("/share");

  render(<App />);
  expect((await textField()).value).toBe("Rye");
  expect(await drafts()).toHaveLength(1);

  // The same link again is another one.
  cleanup();
  open("/share?text=Rye");
  await textField();
  expect(await drafts()).toHaveLength(2);
});

test("a link also takes the shares that waited before it", async () => {
  await shareSignedOut({ text: "Old rye" });
  open("/share?text=Fresh+rye");
  expect((await textField()).value).toBe("Fresh rye");
  await screen.findByText("2 new drafts with what was shared");
  expect(waiting()).toEqual([]);
});

test("never takes two shares for the same one", async () => {
  // Cameras reuse names, and a draft can have changed since.
  for (const content of ["a pig", "a cat", "a cat"]) {
    open(await share({ text: "Rye" }, [{ ...PNG, content }]));
    const field = await textField();
    expect(field.value).toBe("Rye");
    await userEvent.type(field, "!");
    cleanup();
  }
  const files = (await drafts()).map(({ segments }) => segments[0]?.media_ids[0] ?? "");
  const stored = await db.blobs.bulkGet(files);
  expect(await Promise.all(stored.map((file) => file?.blob.text()))).toEqual([
    "a pig",
    "a cat",
    "a cat",
  ]);
});

test("makes no draft before the user sees the page", async () => {
  const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  open("/share?text=Rye");
  await pause();
  expect(await drafts()).toEqual([]);

  visibility.mockReturnValue("visible");
  document.dispatchEvent(new Event("visibilitychange"));
  expect((await textField()).value).toBe("Rye");
});

test("says what does not fit into a draft", async () => {
  open(await share({ text: `${"x".repeat(MAX_TEXT - 1)}🐷` }, [PDF, PNG]));
  const field = await textField();
  // Without half of an emoji.
  expect(field.value).toBe("x".repeat(MAX_TEXT - 1));
  screen.getByText(
    /^“menu.pdf” cannot be used\. .* The text is too long\. Only its first 100,000 characters are here\.$/,
  );
  await screen.findByText("New draft with a part of what was shared");
  expect((await drafts())[0]?.segments[0]?.media_ids).toHaveLength(1);

  // A reload keeps the state of the history.
  cleanup();
  render(<App />);
  await textField();
  expect(screen.queryByText(/menu\.pdf/)).toBeNull();
});

test.each([
  ["an empty link", async () => "/share?text=%20", /^Piggy takes texts, links, images and videos/],
  ["a share that is gone", async () => `/share?id=${newId()}`, /^Piggy takes texts/],
  ["a file of another kind", () => share({}, [HEIC]), /^“a.heic” cannot be used/],
  [
    "a share that the browser had no space for",
    () => {
      put.mockRejectedValue(new DOMException("Full", "QuotaExceededError"));
      vi.spyOn(console, "error").mockImplementation(() => {});
      return share({ text: "Rye" });
    },
    /this browser may be out of space/,
  ],
])("makes no draft of %s", async (_, address, problem) => {
  open(await address());
  await heading("No new draft");
  screen.getByText(problem);
  expect(await drafts()).toEqual([]);
  expect(waiting()).toEqual([]);
});

test.each([
  ["a text", () => vi.spyOn(db.outbox, "add"), "Rye", []],
  ["a file", () => vi.spyOn(db.blobs, "bulkPut"), "", [PNG]],
  ["a text with a file", () => vi.spyOn(db.blobs, "bulkPut"), "Rye", [PNG]],
])("stores %s as a whole or not at all", async (_, store, text, files) => {
  store().mockRejectedValueOnce(new Error("Disk full"));
  open(await share({ text }, files));
  await heading("Not in a draft yet");
  screen.getByText(/Disk full/);
  expect(waiting()).toHaveLength(1);
  expect(await drafts()).toEqual([]);

  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect((await textField()).value).toBe(text);
  const [draft] = await drafts();
  expect(draft?.segments[0]?.media_ids).toHaveLength(files.length);
  expect(waiting()).toEqual([]);
});

test("tries a link again", async () => {
  vi.spyOn(db.outbox, "add").mockRejectedValueOnce(new Error("Disk full"));
  open("/share?text=Rye");
  await userEvent.click(await screen.findByRole("button", { name: "Try again" }));
  expect((await textField()).value).toBe("Rye");
});

test("tries a link again, also if an older share got a draft", async () => {
  await shareSignedOut({ text: "Old rye" });
  const add = db.outbox.add.bind(db.outbox);
  vi.spyOn(db.outbox, "add")
    .mockImplementationOnce(add)
    .mockRejectedValueOnce(new Error("Disk full"));
  open("/share?text=Fresh+rye");
  await userEvent.click(await screen.findByRole("button", { name: "Try again" }));
  expect((await textField()).value).toBe("Fresh rye");
  expect(await drafts()).toHaveLength(2);
});

test("only tries those again that can still work", async () => {
  await shareSignedOut({}, [PNG]);
  vi.spyOn(db.blobs, "bulkPut").mockRejectedValueOnce(new Error("Disk full"));
  open(await share({}, [PDF]));
  await heading("Not in a draft yet");
  screen.getByText(/Disk full.*“menu.pdf” cannot be used/);

  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  await screen.findByText("New draft with what was shared");
  expect(screen.queryByText(/^Another share/)).toBeNull();
  expect(await drafts()).toHaveLength(1);
});

test("deletes what the browser cannot store", async () => {
  vi.spyOn(db.blobs, "bulkPut").mockRejectedValue(new Error("Disk full"));
  await shareSignedOut({}, [PNG]);
  open(await share({ text: "Rye" }, [PNG]));
  await userEvent.click(await screen.findByRole("button", { name: "Delete all 2 shares" }));
  await heading("Drafts");
  expect(kept.size).toBe(0);

  cleanup();
  open("/");
  await heading("Drafts");
  await pause();
  expect(location.pathname).toBe("/drafts");
});

test("tries a share again at the next start, if only another one got a draft", async () => {
  await shareSignedOut({}, [PNG]);
  vi.spyOn(db.blobs, "bulkPut").mockRejectedValueOnce(new Error("Disk full"));
  open(await share({ text: "Rye" }));
  expect((await textField()).value).toBe("Rye");
  await screen.findByText("New draft with what was shared");
  screen.getByText(/^This browser could not store another share yet\..*Disk full/);

  cleanup();
  open("/");
  await screen.findByText("New draft with what was shared");
  expect(await drafts()).toHaveLength(2);
  expect(waiting()).toEqual([]);
});

/** Goes to the settings and signs out there. */
async function signOut() {
  await userEvent.click(screen.getByRole("link", { name: "Settings" }));
  await userEvent.click(screen.getByRole("link", { name: "General" }));
  fetchMock.mockImplementation(async () => new Response(null, { status: 204 }));
  await userEvent.click(await screen.findByRole("button", { name: "Sign out" }));
  await heading("Sign in");
}

test("signing out deletes what was shared", async () => {
  vi.spyOn(db.blobs, "bulkPut").mockRejectedValue(new Error("Disk full"));
  open(await share({}, [PNG]));
  await heading("Not in a draft yet");
  await signOut();
  expect(kept.size).toBe(0);
});

test("neither deleting a share nor signing out needs the caches", async () => {
  const refuse = () => Promise.reject(new DOMException("The operation is insecure."));
  vi.stubGlobal("caches", { open: refuse, match: refuse, has: refuse, delete: refuse });
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.spyOn(db.outbox, "add").mockRejectedValueOnce(new Error("Disk full"));
  open("/share?text=Rye");
  await userEvent.click(await screen.findByRole("button", { name: "Delete it" }));
  await heading("Drafts");
  await signOut();
  expect(screen.queryByText(/did not delete/)).toBeNull();
});

test("signing out says it if what was shared is still there", async () => {
  vi.spyOn(db.blobs, "bulkPut").mockRejectedValue(new Error("Disk full"));
  open(await share({}, [PNG]));
  await heading("Not in a draft yet");
  vi.spyOn(caches, "delete").mockRejectedValue(new Error("Disk broken"));
  await signOut();
  screen.getByText(/did not delete your drafts.*Disk broken/);
});

/** Opens a share, and returns a function that lets the page go on reading it. */
async function openSlowly(address: string) {
  const { match } = caches;
  let release = () => {};
  const gate = new Promise<void>((resolve) => (release = resolve));
  const read = vi.spyOn(caches, "match").mockImplementation(async (...request) => {
    const form = await match(...request);
    await gate;
    return form;
  });
  open(address);
  await waitFor(() => expect(read).toHaveBeenCalled());
  return async () => {
    release();
    await pause();
  };
}

test("stores nothing after somebody signed out", async () => {
  const goOn = await openSlowly(await share({ text: "Rye" }, [PNG]));
  await signOut();
  await goOn();
  const tables = [db.rows, db.outbox, db.blobs];
  expect(await Promise.all(tables.map((table) => table.count()))).toEqual([0, 0, 0]);
});

test("goes on at the next start if the user leaves the page", async () => {
  const goOn = await openSlowly(await share({ text: "Rye" }, [PNG]));
  await userEvent.click(screen.getByRole("link", { name: "Drafts" }));
  await goOn();
  expect(await drafts()).toEqual([]);
  cleanup();
  open("/");
  expect((await textField()).value).toBe("Rye");
});
