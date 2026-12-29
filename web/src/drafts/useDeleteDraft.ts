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
        // The last words can still have been on their way to the database. But what came from another
        // device in the meantime was not on the screen.
        const now = await getRow(db, "post", id);
        const post = view(now?.seq === row.seq ? now : row);
        const { segments, copies } = post ?? { segments: [], copies: [] };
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
