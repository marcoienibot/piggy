import { type MediaById, withAltTexts } from "../publish/content";
import type { Content, Post } from "../sync/db";

/** More than fits into two lines. */
const MAX_PREVIEW = 300;

/** What a list shows of a draft. */
export function previewOf({ segments, channels, variants }: Post, files: MediaById) {
  const own = channels.flatMap((channel) => variants[channel]?.segments ?? []);
  return startOf(withAltTexts([...segments, ...own], files), files) ?? "Empty draft";
}

/** The first words of a post, or else what is attached to it, such as "Image: The red barn". */
export function startOf(segments: Content["segments"], files: MediaById) {
  const text = segments.find(({ text }) => text.trim())?.text;
  if (text) {
    return shortened(text);
  }
  // Several channels can have the same ones.
  const attached = new Map(segments.flatMap(({ media }) => media.map((one) => [one.id, one])));
  if (attached.size === 0) {
    return undefined;
  }
  const isEach = (kind: string) =>
    [...attached.keys()].every((id) => files.get(id)?.mime.startsWith(`${kind}/`));
  // The type of a file can be unknown here until the server is reached.
  const kind = ["image", "video"].find(isEach) ?? "file";
  const what =
    attached.size > 1
      ? `${attached.size} ${kind}s`
      : kind.replace(/^./, (one) => one.toUpperCase());
  const alt = [...attached.values()].find(({ alt_text }) => alt_text.trim())?.alt_text;
  return alt ? `${what}: ${shortened(alt)}` : what;
}

/** The start of a text for a list, which has no room for blank lines. */
function shortened(text: string) {
  const start = text.trimStart().slice(0, 4 * MAX_PREVIEW);
  const lines = start.replace(/\s*\n\s*/g, "\n").trimEnd();
  // Not in the middle of an emoji.
  const characters = [...lines];
  return characters.length > MAX_PREVIEW ? `${characters.slice(0, MAX_PREVIEW).join("")}…` : lines;
}

/** Enough of it to know which draft it is. */
export function nameOf(post: Post, files: MediaById) {
  return [...previewOf(post, files)].slice(0, 60).join("");
}
