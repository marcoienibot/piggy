import { useNotify } from "../Notice";
import { db, type Post } from "../sync/db";
import { deletePost, filesOf, inOrder, restorePost } from "../sync/mutations";

/** Returns a function that deletes a draft and offers to undo it. */
export function useDeleteDraft() {
  const notify = useNotify();
  return async (id: string, post: Post) => {
    try {
      const files = await inOrder(async () => {
        const files = await filesOf(db, post.segments);
        await deletePost(db, id, post);
        return files;
      });
      const undo = () => inOrder(() => restorePost(db, id, post.segments, files));
      notify({ text: "Draft deleted", undo });
    } catch (error) {
      notify({ text: `The draft was not deleted. ${error}` });
    }
  };
}
