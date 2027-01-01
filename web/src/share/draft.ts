import { cannotStore, MAX_TEXT, sortOut } from "../drafts/limits";
import { type Db, getRow, view } from "../sync/db";
import { newId } from "../sync/ids";
import { inOrder, savePost } from "../sync/mutations";
import { forgetShare, keptShares, readShare } from "./kept";

/** The same things shared again within this time are a second tap, and not a second post. */
const AGAIN_MS = 60_000;
const LAST = "last-share";
/** Titles and links that another part repeats are not longer. */
const MAX_REPEATED = 2_000;

export interface Shared {
  /** The id of the draft, if there was something to make one of. */
  draft?: string;
  /** What is missing in it, and why. */
  problem: string;
}

/** Makes a draft of what the address of the page names: a share that the service worker kept, or the text of a link. */
export async function takeShared(db: Db, address: URLSearchParams): Promise<Shared> {
  const id = address.get("id");
  if (!id) {
    return startShared(db, newId(), address);
  }
  // With those from before, which can wait because nobody was signed in. A later one has a page of its own.
  const older = (await keptShares()).filter((kept) => kept < id);
  const problems: string[] = [];
  let draft: string | undefined;
  for (const kept of [...older, id]) {
    const shared = await takeKept(db, kept);
    draft = shared.draft;
    problems.push(shared.problem);
  }
  return { draft, problem: problems.filter(Boolean).join(" ") };
}

async function takeKept(db: Db, id: string): Promise<Shared> {
  const form = await readShare(id);
  if (!form) {
    // Another window can have been faster.
    return { draft: (await getRow(db, "post", id)) && id, problem: "" };
  }
  const shared = await startShared(db, id, form);
  // Only now. If the page closes before that, the next one finds the draft by its id.
  await forgetShare(id);
  return shared;
}

async function startShared(
  db: Db,
  id: string,
  shared: FormData | URLSearchParams,
): Promise<Shared> {
  const all = textOf(shared);
  // Not in the middle of an emoji.
  const text = all.slice(0, MAX_TEXT).replace(/[\uD800-\uDBFF]$/, "");
  const chosen = shared.getAll("files").filter((file) => file instanceof File);
  const { files, problems } = sortOut(chosen);
  if (text !== all) {
    problems.push(
      `The text is too long. Only its first ${MAX_TEXT.toLocaleString("en")} characters are here.`,
    );
  }
  let draft: string | undefined;
  if (files.length > 0) {
    try {
      draft = await inOrder(() => startOnce(db, id, text, files));
    } catch (error) {
      problems.push(cannotStore(error));
    }
  }
  if (!draft && text) {
    draft = await inOrder(() => startOnce(db, id, text, []));
  }
  return { draft, problem: problems.join(" ") };
}

/** Returns the draft that there is already if two windows do this, or if the user shared the same thing twice. */
function startOnce(db: Db, id: string, text: string, files: File[]): Promise<string> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, db.meta, async () => {
    const isThere = async (id: string) => {
      const post = view(await getRow(db, "post", id));
      return post !== null && !post.deleted_at;
    };
    const what = JSON.stringify([text, files.map(({ name, size }) => [name, size])]);
    const last = (await db.meta.get(LAST))?.value as
      | { what: string; id: string; at: number }
      | undefined;
    if (last?.what === what && Date.now() - last.at < AGAIN_MS && (await isThere(last.id))) {
      return last.id;
    }
    if (await getRow(db, "post", id)) {
      return id;
    }
    const stored = files.map((file) => ({ id: newId(), blob: file, name: file.name }));
    await db.blobs.bulkPut(stored);
    await savePost(db, id, [], [{ id: newId(), text, media_ids: stored.map(({ id }) => id) }]);
    await db.meta.put({ key: LAST, value: { what, id, at: Date.now() } });
    return id;
  });
}

/**
 * The title, the text and the link, each in its own paragraph. Many apps put the link into the text, and some the title
 * too, so what another part has already is left out.
 */
export function textOf(shared: FormData | URLSearchParams): string {
  const parts = ["title", "text", "url"]
    .map((name) => shared.get(name))
    .map((part) => (typeof part === "string" ? part.replace(/\r\n?/g, "\n").trim() : ""))
    .filter((part) => part !== "");
  const isRepeated = (part: string, index: number) =>
    parts.some(
      (other, place) => place !== index && has(other, part) && (place < index || !has(part, other)),
    );
  return parts.filter((part, index) => !isRepeated(part, index)).join("\n\n");
}

/**
 * Whether a text has the other one in it as whole words. A longer link is another link. The limits are there because
 * another website can send texts that would keep the browser busy for hours.
 */
function has(text: string, part: string) {
  if (text === part || part.length > MAX_REPEATED) {
    return text === part;
  }
  // With or without a slash at the end, it is the same link.
  const words = part.length > 1 ? part.replace(/\/$/, "") : part;
  for (let at = text.indexOf(words); at >= 0; at = text.indexOf(words, at + 1)) {
    const before = text.slice(0, at).slice(-1);
    const after = text.slice(at + words.length);
    if (/^[\s\p{P}]?$/u.test(before) && /^\p{P}{0,3}(\s|$)/u.test(after)) {
      return true;
    }
  }
  return false;
}
