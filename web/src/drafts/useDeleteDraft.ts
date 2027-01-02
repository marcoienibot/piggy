import { useNotify } from "../Notice";
import type { MediaById } from "../publish/content";
import { db, getRow, NO_CHANNELS, type Row, view } from "../sync/db";
import { deletePost, filesOf, inOrder, restorePost } from "../sync/mutations";
import { segmentsOf } from "../sync/segments";
import { nameOf } from "./preview";

/** Returns a function that deletes a draft and offers to undo it. */
export function useDeleteDraft() {
  const notify = useNotify();
  return (row: Row<"post">, media: MediaById, text?: string) => {
    const { id } = row;
    const post = view(row);
    const restore = inOrder(async () => {
      const shown = post ?? { segments: [], copies: [], ...NO_CHANNELS };
      // The last changes of the user can have been on their way to the database. What came from another
      // device in the meantime is not in `local`.
      const local = (await getRow(db, "post", id))?.local;
      const segments = local?.segments ?? shown.segments;
      const copies = local
        ? shown.copies.filter(({ id }) => local.copies.some((copy) => copy.id === id))
        : shown.copies;
      const variants = local?.variants ?? shown.variants;
      const files = await filesOf(db, segmentsOf({ segments, variants }));
      await deletePost(db, id, { segments, copies, variants });
      return () => restorePost(db, id, segments, files, variants);
    }).catch((error) => {
      replace({ text: `The draft was not deleted. ${error}` });
      return async () => {};
    });
    // Now, because until then the undo of an older change would be offered.
    const replace = notify({
      text: text ?? `Draft deleted: ${post ? nameOf(post, media) : ""}`,
      draft: id,
      // It takes its turn at once, before what the user does next.
      undo: () => inOrder(async () => (await restore)()),
    });
  };
}
