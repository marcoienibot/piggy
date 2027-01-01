import type { Delivery, Post, SavePost, SaveVariant, Segment, Waiting } from "./db";

/** `null` is the text of a channel that has none of its own. */
type Segments = Segment[] | null;

/**
 * What a new draft starts with. It has the id of the draft, so that it is the same one for the editor and for whatever
 * stores the draft before the first word. Otherwise, the server would keep both.
 */
export function firstSegment(post: string): Segment {
  return { id: post, text: "", media_ids: [] };
}

export function isSame(a: Segments, b: Segments) {
  return JSON.stringify(a) === JSON.stringify(b);
}

export function mediaOf(segments: Segments) {
  return segments?.flatMap(({ media_ids }) => media_ids) ?? [];
}

export function uses(segments: Segments, media: Set<string>) {
  return mediaOf(segments).some((id) => media.has(id));
}

export function without<T extends Segments>(segments: T, media: Set<string>): T {
  const rest = segments?.map((segment) => ({
    ...segment,
    media_ids: segment.media_ids.filter((id) => !media.has(id)),
  }));
  return (rest ?? null) as T;
}

/** One of the posts that a text was split into, with the white space that was after it. */
export type Piece = Pick<Segment, "id"> & { space: string };

/**
 * The thread after its pieces became one post again, with what they say now. Those that are gone stay gone. If there
 * are not two of them any more, it is the same thread.
 */
export function joined(thread: Segment[], pieces: Piece[]): Segment[] {
  const there = pieces.flatMap(({ id }) => thread.find((segment) => segment.id === id) ?? []);
  const [first, ...rest] = there;
  if (!first || rest.length === 0) {
    return thread;
  }
  const spaces = new Map(pieces.map(({ id, space }) => [id, space]));
  const text = there.map(({ id, text }) => text + spaces.get(id)).join("");
  const post = { ...first, text, media_ids: [...new Set(mediaOf(there))] };
  return thread.flatMap((segment) =>
    segment === first ? [post] : rest.includes(segment) ? [] : [segment],
  );
}

/** Those of the post, and those that only a channel has. */
export function segmentsOf(post: Pick<Post, "segments" | "variants"> | null | undefined) {
  const variants = Object.values(post?.variants ?? {});
  return [...(post?.segments ?? []), ...variants.flatMap(({ segments }) => segments ?? [])];
}

/** What was published, as the user wrote it: with the names of the address book. */
export function asTyped({
  content,
  texts_with_names,
}: Pick<Delivery, "content" | "texts_with_names">) {
  return content.segments.map((segment, index) => ({
    ...segment,
    text: texts_with_names?.[index] ?? segment.text,
  }));
}

export function isText(
  change: Waiting["change"],
): change is { id: string } & (SavePost | SaveVariant) {
  return change.type === "save_post" || change.type === "save_variant";
}

/** Like comparing the JSON, but objects can have their keys in any order. */
export function isEqual(a: unknown, b: unknown): boolean {
  if (typeof a !== "object" || typeof b !== "object" || !a || !b) {
    return a === b;
  }
  const [mine, others] = [Object.entries(a), new Map(Object.entries(b))];
  return (
    Array.isArray(a) === Array.isArray(b) &&
    mine.length === others.size &&
    mine.every(([key, value]) => others.has(key) && isEqual(value, others.get(key)))
  );
}
