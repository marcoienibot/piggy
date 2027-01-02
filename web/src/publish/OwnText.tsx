import { listed, type NamedChannel } from "../channels/useChannels";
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

  function reset() {
    // The button goes away.
    focusOnTab();
    const restore = inOrder(async () => {
      const files = await filesOf(db, own ?? []);
      await keepFilesOnServer(db, UNDO_MS);
      await saveVariant(db, id, channel.id, own, null);
      const save = () => saveVariant(db, id, channel.id, null, own);
      return () => saveWithFiles(db, id, files, save);
    }).catch((error) => {
      replace({ text: `That did not work. ${error}` });
      return async () => {};
    });
    // Now, because until then the undo of an older change would be offered.
    const replace = notify({
      text: `${channel.platformName} has the shared text again`,
      draft: id,
      // It takes its turn at once, before what the user does next.
      undo: () => inOrder(async () => (await restore)()),
    });
  }

  return isOwn ? (
    <div className="own-text">
      <p>This text is only for {channel.label}.</p>
      <button type="button" className="button secondary" onClick={reset}>
        Use shared text
      </button>
    </div>
  ) : (
    <p className="muted">
      This is the shared text. If you change it here, only {channel.label} gets the change.
    </p>
  );
}

/** For the shared text. What the user types there would go nowhere. A channel that is `published` can have got it. */
export function UnusedText(props: { targets: Target[]; published: NamedChannel[] }) {
  const { targets, published } = props;
  const names = targets.map(({ channel }) => channel.label);
  const have = names.length > 1 ? "have their own" : "has its own";
  return (
    <p>
      No {published.length > 0 && "other "}channel gets this text: {listed(names)} {have}.
    </p>
  );
}
