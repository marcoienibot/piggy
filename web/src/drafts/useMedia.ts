import { useLiveQuery } from "dexie-react-hooks";
import { useEffect, useState } from "react";
import { request } from "../api";
import { db, getRow, view } from "../sync/db";

const RETRY_MS = 10_000;

/** An image or a video, and an address that shows it. */
export function useMedia(id: string) {
  const row = useLiveQuery(() => getRow(db, "media", id), [id]);
  // On its own, because every read makes a new blob, which the page would have to load again.
  const stored = useLiveQuery(async () => ({ blob: (await db.blobs.get(id))?.blob }), [id]);
  const media = view(row);
  const blob = stored?.blob;
  const isVideo = media?.mime.startsWith("video/") ?? false;
  const isUploaded = Boolean(row?.server);

  // Images are kept, so that a draft is complete offline. A video can be too big for that.
  const isMissing = isUploaded && !isVideo && stored !== undefined && !blob;
  useEffect(() => {
    if (!isMissing) {
      return;
    }
    const gone = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    const load = async () => {
      await fetchImage(id, gone.signal).catch(() => {});
      if (!gone.signal.aborted) {
        timer = setTimeout(load, RETRY_MS);
      }
    };
    load();
    return () => {
      gone.abort();
      clearTimeout(timer);
    };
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

  return { row, media, url, isVideo, isUploaded, isMissing };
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
