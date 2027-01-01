import { MAX_TEXT, missing, sortOut } from "../drafts/limits";
import { type Db, getRow } from "../sync/db";
import { newId } from "../sync/ids";
import { inOrder, savePost } from "../sync/mutations";
import { forgetShare, keptShares, readShare } from "./kept";

/** What became of a share. */
export interface Taken {
  /** Also the id of its draft. So it gets no second one from another window, or from a page that is built again. */
  id: string;
  /** Another try only helps one that is `waiting`: the browser could not store it. */
  result: "draft" | "refused" | "waiting";
  /** What is missing in the draft, or why there is none. */
  problem: string;
}

/**
 * Makes drafts of all shares that wait, the oldest one first, and of the one that the page is for. That can be a link,
 * with everything in its address. When the page goes away, it stops: the user can sign out then, and nothing may be
 * stored after that.
 */
export async function takeShared(
  db: Db,
  own: string,
  link: URLSearchParams | null,
  page: AbortSignal,
): Promise<Taken[]> {
  const all: Taken[] = [];
  for (const id of new Set([...(await keptShares()), own])) {
    if (page.aborted) {
      break;
    }
    try {
      const shared = id === own && link ? link : await readShare(id);
      all.push(await take(db, id, shared, page));
    } catch (error) {
      all.push({ id, result: "waiting", problem: `It may be out of space. (${error})` });
    }
  }
  return all;
}

/** Stores all of it, or throws. Files that no post takes do not count. */
async function take(
  db: Db,
  id: string,
  shared: FormData | URLSearchParams,
  page: AbortSignal,
): Promise<Taken> {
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
  const blobs = files.map((file) => ({ id: newId(), blob: file, name: file.name }));
  const isDraft = await inOrder(() =>
    db.transaction("rw", db.rows, db.outbox, db.blobs, async () => {
      if (await getRow(db, "post", id)) {
        return true;
      }
      page.throwIfAborted();
      if (!text && blobs.length === 0) {
        return false;
      }
      await db.blobs.bulkPut(blobs);
      await savePost(db, id, [], [{ id: newId(), text, media_ids: blobs.map(({ id }) => id) }]);
      return true;
    }),
  );
  // If this does not work, the next start finds the draft.
  await forgetShare(id).catch(console.error);
  const problem = problems.join(" ");
  if (isDraft) {
    missing.set(id, problem);
    return { id, result: "draft", problem };
  }
  return {
    id,
    result: "refused",
    problem:
      problem ||
      "Piggy takes texts, links, images and videos. If you shared one of these, this browser may be out of space. Make some room, and share it again.",
  };
}

/**
 * The title, the text and the link, each in its own paragraph. Many apps put the title and the link into the text too. So
 * a title is left out if a line of the text starts with it, and a link if the same one is there already.
 */
export function textOf(shared: FormData | URLSearchParams): string {
  const [title = "", text = "", link = ""] = ["title", "text", "url"].map((name) => {
    const part = shared.get(name);
    return typeof part === "string" ? part.replace(/\r\n?/g, "\n").trim() : "";
  });
  // Not if it is only the start of a word there.
  const isTitleThere = `\n${text}`
    .split(`\n${title}`)
    .slice(1)
    .some((after) => !/^[\p{L}\p{N}]/u.test(after));
  const words = [isTitleThere ? "" : title, text].filter(Boolean).join("\n\n");
  const links = words.match(/https?:\/\/\S+/g) ?? [];
  // With or without a slash, and with the full stop of its sentence, it is the same one.
  const start = link.replace(/\/$/, "");
  const isLinkThere = links.some(
    (other) => other.startsWith(start) && /^\p{P}{0,3}$/u.test(other.slice(start.length)),
  );
  return [words, isLinkThere ? "" : link].filter(Boolean).join("\n\n");
}
