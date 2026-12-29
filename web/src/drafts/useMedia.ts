import { useLiveQuery } from "dexie-react-hooks";
import { useEffect, useState } from "react";
import { request } from "../api";
import { db, getRow, view } from "../sync/db";

/** An image or a video, and an address that shows it. */
export function useMedia(id: string) {
  const stored = useLiveQuery(async () => {
    const row = await getRow(db, "media", id);
    return { row, media: view(row), blob: (await db.blobs.get(id))?.blob };
  }, [id]);
  const media = stored?.media;
  const blob = stored?.blob;
  const isVideo = media?.mime.startsWith("video/") ?? false;
  const isUploaded = Boolean(stored?.row?.server);

  // Images are kept, so that a draft is complete offline. A video can be too big for that.
  const isMissing = isUploaded && !isVideo && !blob;
  useEffect(() => {
    if (!isMissing) {
      return;
    }
    const gone = new AbortController();
    const load = () => fetchImage(id, gone.signal).catch(() => {});
    load();
    window.addEventListener("online", load, { signal: gone.signal });
    return () => gone.abort();
  }, [id, isMissing]);

  const [url, setUrl] = useState<string>();
  useEffect(() => {
    if (blob) {
      const url = URL.createObjectURL(blob);
      setUrl(url);
      return () => URL.revokeObjectURL(url);
    }
    setUrl(isVideo && isUploaded ? `/api/media/${id}` : undefined);
  }, [blob, id, isVideo, isUploaded]);

  return { row: stored?.row, media, url, isVideo, isUploaded, isStored: Boolean(blob) };
}

async function fetchImage(id: string, signal: AbortSignal) {
  const response = await request("GET", `/api/media/${id}`, { signal, timeout: 120_000 });
  if (response.ok) {
    const blob = await response.blob();
    signal.throwIfAborted();
    await db.transaction("rw", db.rows, db.blobs, async () => {
      if (await getRow(db, "media", id)) {
        await db.blobs.put({ id, blob });
      }
    });
  }
}
