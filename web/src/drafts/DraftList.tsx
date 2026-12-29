import { useLiveQuery } from "dexie-react-hooks";
import { Link, useNavigate } from "react-router";
import { PageHeading } from "../PageHeading";
import { db, type Post, type Row, rowsOf, view } from "../sync/db";
import { createdAt, newId } from "../sync/ids";
import { previewOf } from "./preview";
import { useDeleteDraft } from "./useDeleteDraft";
import { useMedia } from "./useMedia";

const dates = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" });

export function DraftList() {
  const rows = useLiveQuery(() => rowsOf(db, "post").reverse().toArray()) as
    | Row<"post">[]
    | undefined;
  const drafts = rows?.flatMap((row) => {
    const post = view(row);
    return post && !post.deleted_at ? [{ row, post }] : [];
  });
  const navigate = useNavigate();

  return (
    <>
      <div className="page-header">
        <PageHeading title="Drafts" />
        <button type="button" className="button" onClick={() => navigate(`/drafts/${newId()}`)}>
          New draft
        </button>
      </div>
      {drafts?.length === 0 && (
        <div className="empty">
          <h2>No drafts yet</h2>
          <p>Posts you are working on will be listed here.</p>
        </div>
      )}
      {drafts && drafts.length > 0 && (
        <ul className="drafts">
          {drafts.map(({ row, post }) => (
            <DraftItem key={row.id} row={row} post={post} />
          ))}
        </ul>
      )}
    </>
  );
}

function DraftItem({ row, post }: { row: Row<"post">; post: Post }) {
  const deleteDraft = useDeleteDraft();
  const preview = previewOf(post);
  const mediaId = post.segments.flatMap(({ media_ids }) => media_ids)[0];
  const facts = [dates.format(createdAt(row.id))];
  if (post.segments.length > 1) {
    facts.push(`${post.segments.length} posts`);
  }
  return (
    <li className="draft">
      <Link className="draft-link" to={`/drafts/${row.id}`}>
        <span className="preview">{preview}</span>
        <span className="muted">
          {facts.join(" · ")}
          {post.copies.length > 0 && <span className="badge">Two versions</span>}
          {row.local && <span className="badge">Not on the server yet</span>}
        </span>
      </Link>
      {mediaId && <Thumbnail id={mediaId} />}
      <button
        type="button"
        className="icon-button"
        aria-label={`Delete draft: ${preview.slice(0, 60)}`}
        onClick={() => deleteDraft(row.id, post)}
      >
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <path d="M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13M10 11v5M14 11v5" />
        </svg>
      </button>
    </li>
  );
}

function Thumbnail({ id }: { id: string }) {
  const { media, url, isVideo } = useMedia(id);
  if (!url) {
    return null;
  }
  return isVideo ? (
    <video src={url} muted playsInline preload="metadata" className="thumbnail" />
  ) : (
    <img src={url} alt={media?.alt_text} className="thumbnail" />
  );
}
