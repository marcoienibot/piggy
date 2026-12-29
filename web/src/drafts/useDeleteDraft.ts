import { useNotify } from "../Notice";
import { db, getRow, type Row, view } from "../sync/db";
import { deletePost, filesOf, inOrder, restorePost } from "../sync/mutations";

/** Returns a function that deletes a draft and offers to undo it. */
export function useDeleteDraft() {
  const notify = useNotify();
  return async (row: Row<"post">) => {
    const { id } = row;
    try {
      const undo = await inOrder(async () => {
        const shown = view(row) ?? { segments: [], copies: [] };
        // The last changes of the user can have been on their way to the database. What came from another
        // device in the meantime is not in `local`.
        const local = (await getRow(db, "post", id))?.local;
        const segments = local?.segments ?? shown.segments;
        const copies = local
          ? shown.copies.filter(({ id }) => local.copies.some((copy) => copy.id === id))
          : shown.copies;
        const files = await filesOf(db, segments);
        await deletePost(db, id, { segments, copies });
        return () => inOrder(() => restorePost(db, id, segments, files));
      });
      notify({ text: "Draft deleted", undo });
    } catch (error) {
      notify({ text: `The draft was not deleted. ${error}` });
    }
  };
}
