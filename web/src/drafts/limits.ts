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

/** Why a file cannot be used. Checked here too, because the server may only see it much later. */
export function problemWith(file: File): string | null {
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
