import { useMedia } from "./useMedia";

/** `alt` is for when the image goes out, or went out, with another text than the one that it has now. */
export function Thumbnail({ id, alt }: { id: string; alt?: string }) {
  const { media, url, isVideo } = useMedia(id);
  if (!url) {
    return null;
  }
  return isVideo ? (
    <video src={url} muted playsInline preload="metadata" className="thumbnail" />
  ) : (
    <img src={url} alt={alt ?? media?.alt_text} className="thumbnail" />
  );
}
