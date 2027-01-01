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
import { deletePost } from "../sync/mutations";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";
import { takeShared, textOf } from "./draft";
import { readForm } from "./form";

const BOUNDARY = "----WebKitFormBoundaryPqkK0eQfrbAJMLQu";
const TYPE = `multipart/form-data; boundary=${BOUNDARY}`;
const PNG = { name: "pig.png", type: "image/png", content: "a pig" };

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

/** What the service worker keeps, by its address. */
const kept = new Map<string, { body: Blob; type: string }>();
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
  vi.stubGlobal("caches", {
    open: async () => ({
      put,
      keys: async () => [...kept.keys()].map((url) => ({ url })),
      delete: async (address: string) => kept.delete(address),
    }),
    match: async (address: string) => {
      const found = kept.get(address);
      const headers = { "Content-Type": found?.type ?? "" };
      return found && new Response(found.body as BodyInit, { headers });
    },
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
  ["a title with the text", { title: "Rye is here", text: "Rye" }, "Rye is here"],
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
  expect(textOf(new URLSearchParams({ title: "(", text: `${long}x`, url: `${long}y` }))).toBe(
    `(\n\n${long}x\n\n${long}y`,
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
  const other = newId();
  await takeShared(db, new URLSearchParams({ text: `Another ${other}` }));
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

test("finds what was shared again after the app was closed", async () => {
  await share({ text: "Old rye" }, [{ name: "a.heic", type: "image/heic", content: "x" }]);
  const address = await share({ text: "Fresh rye" });
  open("/");
  expect((await textField()).value).toBe("Fresh rye");
  screen.getByText(/^“a.heic” cannot be used/);
  const texts = (await drafts()).map(({ segments }) => segments[0]?.text);
  expect(texts).toEqual(["Old rye", "Fresh rye"]);

  // Another window wanted to do the same, but the user looks at it only now.
  cleanup();
  open(address);
  expect((await textField()).value).toBe("Fresh rye");
  expect(await drafts()).toHaveLength(2);
});

test("forgets a share that nobody picked up for a week", async () => {
  const day = 24 * 60 * 60_000;
  const now = vi.spyOn(Date, "now").mockReturnValue(Date.now() - 8 * day);
  await share({ text: "Old rye" });
  now.mockRestore();
  open("/");
  await heading("Drafts");
  await waitFor(() => expect(kept.size).toBe(0));
  expect(await drafts()).toEqual([]);
});

test("a link starts a draft, and only text comes out of it", async () => {
  const text = "<b>Rye</b> @{Alice}";
  open(`/share?${new URLSearchParams({ text, url: LINK, channels: "all", at: "1" })}`);
  expect((await textField()).value).toBe(`${text}\n\n${LINK}`);
  const [draft] = await drafts();
  expect(draft).toMatchObject({ channels: [], variants: {} });
  expect(location.search).toBe("");
});

test("two windows and a second tap make one draft", async () => {
  const id = (await share({ text: "Rye" }, [PNG])).split("=")[1] ?? "";
  const again = (await share({ text: "Rye" }, [PNG])).split("=")[1] ?? "";
  const address = (id: string) => new URLSearchParams({ id });
  const taken = await Promise.all([id, id, again].map((id) => takeShared(db, address(id))));
  expect(new Set(taken.map(({ draft }) => draft)).size).toBe(1);
  // The page was closed before it could forget the share.
  expect((await takeShared(db, address(id))).draft).toBe(taken[0]?.draft);
  expect(await drafts()).toHaveLength(1);
  expect(await db.blobs.count()).toBe(1);

  const link = new URLSearchParams({ text: "A link" });
  const links = await Promise.all([takeShared(db, link), takeShared(db, link)]);
  expect(links[0]).toEqual(links[1]);
  expect(await drafts()).toHaveLength(2);
});

test("the same again is a new draft if the first one is deleted, or later", async () => {
  const link = new URLSearchParams({ text: "Rye" });
  const { draft = "" } = await takeShared(db, link);
  await deletePost(db, draft, { segments: [], copies: [] });
  const second = await takeShared(db, link);
  expect(second.draft).not.toBe(draft);

  vi.spyOn(Date, "now").mockReturnValue(Date.now() + 61_000);
  expect((await takeShared(db, link)).draft).not.toBe(second.draft);
});

test("makes no draft before the user sees the page", async () => {
  const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  open("/share?text=Rye");
  await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
  expect(await drafts()).toEqual([]);

  visibility.mockReturnValue("visible");
  document.dispatchEvent(new Event("visibilitychange"));
  expect((await textField()).value).toBe("Rye");
});

test("says what does not fit into a draft", async () => {
  const pdf = { name: "menu.pdf", type: "application/pdf", content: "%PDF" };
  open(await share({ text: `${"x".repeat(MAX_TEXT - 1)}🐷` }, [pdf, PNG]));
  const field = await textField();
  // Without half of an emoji.
  expect(field.value).toBe("x".repeat(MAX_TEXT - 1));
  screen.getByText(
    /^“menu.pdf” cannot be used\. .* The text is too long\. Only its first 100,000 characters are here\.$/,
  );
  await screen.findByText("New draft with a part of what was shared");
  expect((await drafts())[0]?.segments[0]?.media_ids).toHaveLength(1);
});

test.each([
  ["an empty link", async () => "/share?text=%20", /^Piggy takes texts, links, images and videos/],
  ["a share that is gone", async () => `/share?id=${newId()}`, /^Piggy takes texts/],
  [
    "a file of another kind",
    () => share({}, [{ name: "a.heic", type: "image/heic", content: "x" }]),
    /^“a.heic” cannot be used/,
  ],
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
  expect(kept.size).toBe(0);
});

test("keeps the text if the browser cannot store the files", async () => {
  vi.spyOn(db.blobs, "bulkPut").mockRejectedValueOnce(new Error("Disk full"));
  open(await share({ text: "Rye" }, [PNG]));
  expect((await textField()).value).toBe("Rye");
  screen.getByText(/^This browser cannot store files.*Disk full/);
  expect((await drafts())[0]?.segments[0]?.media_ids).toEqual([]);
});

test("keeps a share that the browser cannot store as a draft", async () => {
  const add = vi.spyOn(db.outbox, "add").mockRejectedValueOnce(new Error("Disk full"));
  open(await share({ text: "Rye" }));
  await heading("Not in a draft yet");
  screen.getByText(/Disk full/);
  expect(kept.size).toBe(1);

  add.mockRestore();
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect((await textField()).value).toBe("Rye");
});
