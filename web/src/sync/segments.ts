import type { Post, SavePost, SaveVariant, Segment, Waiting } from "./db";

/** `null` is the text of a channel that has none of its own. */
type Segments = Segment[] | null;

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

/** Those of the post, and those that only a channel has. */
export function segmentsOf(post: Pick<Post, "segments" | "variants"> | null | undefined) {
  const variants = Object.values(post?.variants ?? {});
  return [...(post?.segments ?? []), ...variants.flatMap(({ segments }) => segments ?? [])];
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
