import type { Post } from "../sync/db";

/** The first words of a draft. */
export function previewOf({ segments }: Post) {
  const text = segments.find(({ text }) => text.trim())?.text;
  if (text) {
    return text;
  }
  return segments.some(({ media_ids }) => media_ids.length > 0) ? "No text yet" : "Empty draft";
}

/** Enough of it to know which draft it is. */
export function nameOf(post: Post) {
  return previewOf(post).slice(0, 60);
}
