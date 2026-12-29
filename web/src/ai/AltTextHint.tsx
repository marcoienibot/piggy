import { useLiveQuery } from "dexie-react-hooks";
import { db, getRow, type Row, view } from "../sync/db";
import { useAi } from "./AiProvider";
import { useSettings } from "./useSettings";

/** Says that the AI is not done with these images yet, because a post does not wait for it. */
export function AltTextHint({ images }: { images: string[] }) {
  const { isReady } = useAi();
  const willDescribe = useSettings()?.describe_images !== false && isReady;
  const rows = useLiveQuery(
    () => Promise.all(images.map((id) => getRow(db, "media", id))),
    [images.join()],
  );
  function isWaiting(row: Row<"media"> | undefined) {
    const media = view(row);
    // The AI starts once the server has the image.
    const isNew = willDescribe && !row?.server && media?.mime.startsWith("image/");
    return media?.alt_source === "pending" || (isNew && media?.alt_text === "");
  }
  return rows?.some(isWaiting) ? (
    <p className="muted">
      The AI is still writing alt texts. The post goes out with those that are there when you press
      the button.
    </p>
  ) : null;
}
