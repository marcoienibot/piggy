import { UNDO_MS, useNotify } from "../Notice";
import { db, type Post } from "../sync/db";
import { filesOf, inOrder, saveVariant, saveWithFiles } from "../sync/mutations";
import { keepFilesOnServer } from "../sync/outbox";
import type { Target } from "./check";
import { focusOnTab } from "./focus";

/** Says whether a channel has a text of its own, and gives it the shared one back. */
export function OwnText({ id, post, target }: { id: string; post: Post; target: Target }) {
  const notify = useNotify();
  const { channel, isOwn } = target;
  const own = post.variants[channel.id]?.segments ?? null;

  async function reset() {
    // The button goes away.
    focusOnTab();
    await inOrder(async () => {
      const files = await filesOf(db, own ?? []);
      await keepFilesOnServer(db, UNDO_MS);
      await saveVariant(db, id, channel.id, own, null);
      notify({
        text: `${channel.platformName} has the shared text again`,
        undo: () =>
          inOrder(() =>
            saveWithFiles(db, id, files, () => saveVariant(db, id, channel.id, null, own)),
          ),
      });
    }).catch((error) => notify({ text: `That did not work. ${error}` }));
  }

  return isOwn ? (
    <div className="own-text">
      <p>This text is only for {channel.label}.</p>
      <button type="button" className="button secondary" onClick={reset}>
        Use the shared text again
      </button>
    </div>
  ) : (
    <p className="muted">
      This is the shared text. If you change it here, only {channel.label} gets the change.
    </p>
  );
}
