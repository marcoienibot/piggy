import { useNavigate } from "react-router";
import { useNotify } from "../Notice";
import { isLive, type Progress } from "../publish/progress";
import { settingsForCopy } from "../publish/settings/fields";
import { db, getRow, view } from "../sync/db";
import { inOrder, startDraft } from "../sync/mutations";
import { hasUnsaved } from "../sync/unsaved";
import { useAction } from "../useAction";

/** Copies a post into a new draft, and opens that. */
export function useDuplicate(id: string, progress: Progress[]) {
  const notify = useNotify();
  const navigate = useNavigate();
  const { busy, run } = useAction();

  async function copy() {
    if (hasUnsaved()) {
      throw new Error("This browser could not store your last change.");
    }
    // The last words of the user can have been on their way until now, so they are not on the page yet.
    const post = view(await getRow(db, "post", id));
    if (!post) {
      throw new Error("It does not exist any more.");
    }
    // The user can have taken out a channel that has the post already. The page still shows it as chosen.
    const live = progress.filter(isLive).map(({ channel }) => channel);
    const variants = Object.entries(post.variants).map(([channel, variant]) => [
      channel,
      { ...variant, settings: settingsForCopy(variant.settings) },
    ]);
    return startDraft(db, {
      segments: post.segments,
      channels: [...new Set([...post.channels, ...live])],
      variants: Object.fromEntries(variants),
      // What the agent wrote is in the copy too, also what the user has not looked at yet.
      origin: post.origin,
    });
  }

  const duplicate = () =>
    run(async () => {
      try {
        navigate(`/drafts/${await inOrder(copy)}`);
        notify({ text: "Copied to a new draft." });
      } catch (error) {
        notify({ text: `The post was not duplicated. ${error}` });
      }
    });
  return { busy, duplicate };
}
