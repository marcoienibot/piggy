import { useNotify } from "../Notice";
import { db, getRow, NO_CHANNELS, type Row, view } from "../sync/db";
import { deletePost, filesOf, inOrder, restorePost } from "../sync/mutations";
import { segmentsOf } from "../sync/segments";

/** Returns a function that deletes a draft and offers to undo it. */
export function useDeleteDraft() {
  const notify = useNotify();
  return async (row: Row<"post">, text = "Draft deleted") => {
    const { id } = row;
    try {
      const undo = await inOrder(async () => {
        const shown = view(row) ?? { segments: [], copies: [], ...NO_CHANNELS };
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
        return () => inOrder(() => restorePost(db, id, segments, files, variants));
      });
      notify({ text, undo });
    } catch (error) {
      notify({ text: `The draft was not deleted. ${error}` });
    }
  };
}
