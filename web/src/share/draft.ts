import { cannotStore, MAX_TEXT, missing, sortOut } from "../drafts/limits";
import { type Db, getRow } from "../sync/db";
import { newId } from "../sync/ids";
import { inOrder, savePost } from "../sync/mutations";
import { forgetShare, keptShares, readShare } from "./kept";

/** Titles and links that another part repeats are not longer. */
const MAX_REPEATED = 2_000;

/** What became of one share. */
export interface Shared {
  /** The id of its draft, if it has one. */
  draft?: string;
  /** What is missing in the draft, or why there is none. */
  problem: string;
  /** The browser could not store it. It is still there, so another try can help. */
  isWaiting?: boolean;
}

const NOTHING =
  "Piggy takes texts, links, images and videos. If you shared one of these, this browser may be out of space. Make some room, and share it again.";

/**
 * Makes a draft of what the address of the page names: a share that the service worker kept, or the text of a link.
 * With a share, those before it get drafts too, if they still wait. For example, nobody was signed in.
 */
export async function takeShared(db: Db, address: URLSearchParams): Promise<Shared[]> {
  const own = address.get("id");
  const older = own ? (await keptShares()).filter((id) => id < own) : [];
  const all: Shared[] = [];
  for (const id of [...older, own]) {
    try {
      const shared = await (id ? takeKept(db, id) : startShared(db, newId(), address));
      if (shared) {
        all.push(shared);
      } else if (id === own) {
        all.push({ problem: NOTHING });
      }
    } catch (error) {
      all.push({ problem: `It may be out of space. (${error})`, isWaiting: true });
    }
  }
  return all;
}

async function takeKept(db: Db, id: string): Promise<Shared | undefined> {
  const form = await readShare(id);
  if (!form) {
    // Another window can have been faster.
    return (await getRow(db, "post", id)) && { draft: id, problem: "" };
  }
  const shared = await startShared(db, id, form);
  // Only now. If the page closes before that, the next one finds the draft by its id.
  await forgetShare(id);
  return shared;
}

/** Throws if the browser could store nothing of it. */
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
  if (!text && files.length === 0) {
    return { problem: problems.join(" ") || NOTHING };
  }
  if (text !== all) {
    problems.push(
      `The text is too long. Only its first ${MAX_TEXT.toLocaleString("en")} characters are here.`,
    );
  }
  const start = (files: File[]) => inOrder(() => startOnce(db, id, text, files));
  try {
    await start(files);
  } catch (error) {
    if (!text || files.length === 0) {
      throw error;
    }
    problems.push(cannotStore(error));
    await start([]);
  }
  const problem = problems.join(" ");
  missing.set(id, problem);
  return { draft: id, problem };
}

/** Two windows can do this for the same share. */
function startOnce(db: Db, id: string, text: string, files: File[]): Promise<void> {
  return db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
    if (await getRow(db, "post", id)) {
      return;
    }
    const stored = files.map((file) => ({ id: newId(), blob: file, name: file.name }));
    await db.blobs.bulkPut(stored);
    await savePost(db, id, [], [{ id: newId(), text, media_ids: stored.map(({ id }) => id) }]);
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
    // A title can be the end of a link, as in "/wiki/Bread" or "#Bread". That does not say it again.
    const isStart = /^[\s\p{P}]?$/u.test(before) && !/[/#.&?%@_-]/.test(before);
    if (isStart && /^\p{P}{0,3}(\s|$)/u.test(after)) {
      return true;
    }
  }
  return false;
}
