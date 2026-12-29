import type { Segment } from "./db";

export function isSame(a: Segment[], b: Segment[]) {
  return JSON.stringify(a) === JSON.stringify(b);
}

export function mediaOf(segments: Segment[]) {
  return segments.flatMap(({ media_ids }) => media_ids);
}

export function uses(segments: Segment[], media: Set<string>) {
  return mediaOf(segments).some((id) => media.has(id));
}

export function without(segments: Segment[], media: Set<string>): Segment[] {
  return segments.map((segment) => ({
    ...segment,
    media_ids: segment.media_ids.filter((id) => !media.has(id)),
  }));
}
