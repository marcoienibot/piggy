/** What the server accepts. Keep in step with crates/server/src/media.rs. */
export const ACCEPTED_TYPES = [
  "image/jpeg",
  "image/png",
  "image/gif",
  "image/webp",
  "video/mp4",
  "video/quicktime",
  "video/webm",
];
const MAX_BYTES = 2 ** 30;

/** Far below what the server refuses: two devices that both add something can end up with more. */
export const MAX_SEGMENTS = 100;
export const MAX_MEDIA = 50;
export const MAX_TEXT = 100_000;

/** Which of the files a post takes that has `count` already, and what is wrong with the others. */
export function sortOut(chosen: File[], count = 0): { files: File[]; problems: string[] } {
  const problems = chosen.map(problemWith).filter((problem) => problem !== null);
  const files = chosen.filter((file) => problemWith(file) === null);
  if (count + files.length > MAX_MEDIA) {
    problems.push(`A post can have at most ${MAX_MEDIA} images and videos.`);
    return { files: [], problems };
  }
  return { files, problems };
}

export function cannotStore(error: unknown) {
  return `This browser cannot store files. It may be out of space, or this is a private window. (${error})`;
}

/** What did not get into a new draft, and why, by the id of the draft. Its page says it once. */
export const missing = new Map<string, string>();

/** Why a file cannot be used. Checked here too, because the server may only see it much later. */
function problemWith(file: File): string | null {
  if (!ACCEPTED_TYPES.includes(file.type)) {
    return `“${file.name}” cannot be used. Choose a JPEG, PNG, GIF or WebP image, or an MP4, MOV or WebM video.`;
  }
  if (file.size === 0) {
    return `“${file.name}” is empty.`;
  }
  if (file.size > MAX_BYTES) {
    return `“${file.name}” is too large. The limit is 1 GB.`;
  }
  return null;
}
