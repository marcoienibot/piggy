import { useMedia } from "./useMedia";

export function Thumbnail({ id }: { id: string }) {
  const { media, url, isVideo } = useMedia(id);
  if (!url) {
    return null;
  }
  return isVideo ? (
    <video src={url} muted playsInline preload="metadata" className="thumbnail" />
  ) : (
    <img src={url} alt={media?.alt_text} className="thumbnail" />
  );
}
