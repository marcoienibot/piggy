import { useMemo } from "react";
import { useEdited } from "../../drafts/useEdited";
import { db, getRow, type Post, view } from "../../sync/db";
import { inOrder, saveSettings } from "../../sync/mutations";
import { changeAt, valueAt } from "./paths";

/** Where a setting is. */
export interface Place {
  post: Post;
  /** Of the row of the post. */
  version: number;
  postId: string;
  channelId: string;
}

/** One setting of a channel, stored whenever it changes. */
export function useSetting({ post, version, postId, channelId }: Place, path: string) {
  const settings = post.variants[channelId]?.settings;
  const stored = useMemo(
    () => ({ value: valueAt(settings, path), version }),
    [settings, path, version],
  );
  const save = (change: (latest: unknown) => unknown) => saveAt(postId, channelId, path, change);
  const { value, edit } = useEdited(stored, (_, to) => save(() => to));
  return {
    value,
    change: (value: unknown) => edit(() => value),
    /** Adds to a list, whatever it has by then. */
    add: (item: unknown) =>
      inOrder(() => save((latest) => [...(Array.isArray(latest) ? latest : []), item])),
  };
}

function saveAt(post: string, channel: string, path: string, change: (latest: unknown) => unknown) {
  return db.transaction("rw", db.rows, db.outbox, async () => {
    // Settings that are inside of each other are saved together, so the others have to be the latest.
    const latest = view(await getRow(db, "post", post))?.variants[channel]?.settings ?? {};
    const settings = changeAt(latest, path, change(valueAt(latest, path)) ?? null);
    return saveSettings(db, post, channel, { settings });
  });
}
