import { useLiveQuery } from "dexie-react-hooks";
import { Navigate, useNavigate, useParams } from "react-router";
import { useChannels } from "../channels/useChannels";
import { PageHeading } from "../PageHeading";
import { PostEditor } from "../publish/PostEditor";
import { isLive, isOpen, type Progress } from "../publish/progress";
import { useLastChannels, useProgress } from "../publish/usePublishing";
import { db, getRow, view } from "../sync/db";
import { inOrder, savePost } from "../sync/mutations";
import { previewOf } from "./preview";
import { useDeleteDraft } from "./useDeleteDraft";
import { useDuplicate } from "./useDuplicate";

const UUID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;

export function DraftPage() {
  const { id = "" } = useParams();
  // The key makes sure that nothing of one draft is ever shown or saved in another.
  return UUID.test(id) ? <Draft key={id} id={id} /> : <Navigate to="/drafts" replace />;
}

/** A draft that does not exist yet is an empty page. The first change creates it. */
function Draft({ id }: { id: string }) {
  const row = useLiveQuery(async () => (await getRow(db, "post", id)) ?? null, [id]);
  const progress = useProgress(id);
  const channels = useChannels();
  const lastChannels = useLastChannels(id);
  const deleteDraft = useDeleteDraft();
  const navigate = useNavigate();
  if (row === undefined || !progress || !channels || !lastChannels) {
    return null;
  }

  const post = view(row);
  if (post?.deleted_at) {
    return (
      <>
        <PageHeading title="Draft" />
        <div className="empty">
          <h2>This draft was deleted</h2>
          <p dir="auto">{previewOf(post)}</p>
          <p className="muted">
            Restoring it brings back the text, and the images and videos that were uploaded already.
          </p>
          <button
            type="button"
            className="button"
            onClick={() => inOrder(() => savePost(db, id, post.segments, post.segments))}
          >
            Restore
          </button>
        </div>
      </>
    );
  }

  return (
    <>
      <div className="page-header">
        <PageHeading title={titleFor(progress)} />
        {row && post && (
          // The second click of a double click on "Duplicate" arrives on the page of the copy, where each of these
          // buttons can be at that place. So neither takes it, if the browser counts the clicks. Safari on iOS does not.
          <div className="actions">
            {!progress.some(isOpen) && (
              <button
                type="button"
                className="button secondary"
                onClick={({ detail }) => {
                  if (detail > 1) {
                    return;
                  }
                  navigate("/drafts");
                  deleteDraft(
                    row,
                    progress.some(isLive)
                      ? "Deleted here. The platforms still have the post."
                      : undefined,
                  );
                }}
              >
                Delete
              </button>
            )}
            <DuplicateButton id={id} progress={progress} />
          </div>
        )}
      </div>
      <PostEditor {...{ id, row, progress, channels, lastChannels }} />
    </>
  );
}

function DuplicateButton({ id, progress }: { id: string; progress: Progress[] }) {
  const { busy, duplicate } = useDuplicate(id, progress);
  return (
    <button
      type="button"
      className="button secondary"
      aria-busy={busy}
      onClick={({ detail }) => detail < 2 && duplicate()}
    >
      Duplicate
    </button>
  );
}

function titleFor(progress: Progress[]) {
  const open = progress.filter(isOpen);
  if (open.length > 0) {
    // Without a time, it goes out now, or nobody knows whether it did.
    return open.some(({ due_at }) => due_at !== null) ? "Scheduled post" : "Post";
  }
  return progress.some(isLive) ? "Published post" : "Draft";
}
