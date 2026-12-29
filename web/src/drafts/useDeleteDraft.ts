import { useNotify } from "../Notice";
import { db, type Post } from "../sync/db";
import { deletePost, savePost } from "../sync/mutations";

/** Returns a function that deletes a draft and offers to undo it. */
export function useDeleteDraft() {
  const notify = useNotify();
  return async (id: string, { segments }: Post) => {
    try {
      await deletePost(db, id, segments);
      notify({ text: "Draft deleted", undo: () => savePost(db, id, segments, segments) });
    } catch (error) {
      notify({ text: `The draft was not deleted. ${error}` });
    }
  };
}
