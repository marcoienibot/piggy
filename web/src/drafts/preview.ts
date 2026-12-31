import type { Post } from "../sync/db";

/** More than fits into two lines. */
const MAX_PREVIEW = 300;

/** The first words of a draft. */
export function previewOf({ segments }: Post) {
  const text = segments.find(({ text }) => text.trim())?.text;
  if (text) {
    return shortened(text);
  }
  return segments.some(({ media_ids }) => media_ids.length > 0) ? "No text yet" : "Empty draft";
}

/** The start of a text for a list, which has no room for blank lines. */
export function shortened(text: string) {
  const start = text.trimStart().slice(0, 4 * MAX_PREVIEW);
  const lines = start.replace(/\s*\n\s*/g, "\n").trimEnd();
  // Not in the middle of an emoji.
  const characters = [...lines];
  return characters.length > MAX_PREVIEW ? `${characters.slice(0, MAX_PREVIEW).join("")}…` : lines;
}

/** Enough of it to know which draft it is. */
export function nameOf(post: Post) {
  return [...previewOf(post)].slice(0, 60).join("");
}
