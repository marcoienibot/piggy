import { memo } from "react";
import { Link, useNavigate } from "react-router";
import { Icon } from "../Icon";
import { PageHeading } from "../PageHeading";
import { needsAttention } from "../publish/progress";
import type { PostWithProgress } from "../publish/usePublishing";
import { Search } from "../search/Search";
import { useSearch } from "../search/useSearch";
import { createdAt, newId } from "../sync/ids";
import { nameOf, previewOf } from "./preview";
import { Thumbnail } from "./Thumbnail";
import { useDeleteDraft } from "./useDeleteDraft";

const dates = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" });

export function DraftList() {
  const search = useSearch("drafts");
  const { all, shown } = search;
  const navigate = useNavigate();

  return (
    <>
      <div className="page-header">
        <PageHeading title="Drafts" isReady={shown !== undefined} />
        <button type="button" className="button" onClick={() => navigate(`/drafts/${newId()}`)}>
          New draft
        </button>
      </div>
      {all?.length === 0 && (
        <div className="empty">
          <h2>No drafts yet</h2>
          <p>Posts you are working on will be listed here.</p>
        </div>
      )}
      {all && all.length > 0 && (
        <Search {...search}>
          <ul className="drafts">
            {shown?.map((entry) => (
              <DraftItem key={entry.row.id} {...entry} />
            ))}
          </ul>
        </Search>
      )}
    </>
  );
}

/** A search keeps those that it finds. */
const DraftItem = memo(function DraftItem({ row, post, progress }: PostWithProgress) {
  const deleteDraft = useDeleteDraft();
  const mediaId = post.segments.flatMap(({ media_ids }) => media_ids)[0];
  const facts = [dates.format(createdAt(row.id))];
  if (post.segments.length > 1) {
    facts.push(`${post.segments.length} posts`);
  }
  return (
    <li className="draft">
      <Link className="draft-link" to={`/drafts/${row.id}`}>
        <span className="preview" dir="auto">
          {previewOf(post)}
        </span>
        <span className="muted">
          {facts.join(" · ")}
          {post.origin && <span className="badge">With {post.origin}</span>}
          {post.copies.length > 0 && <span className="badge">Two versions</span>}
          {row.local && <span className="badge">Not on the server yet</span>}
          {progress.some((one) => needsAttention(one, post)) && (
            <span className="badge">Not published</span>
          )}
        </span>
      </Link>
      {mediaId && <Thumbnail id={mediaId} />}
      <button
        type="button"
        className="icon-button"
        aria-label={`Delete draft: ${nameOf(post)}`}
        onClick={({ currentTarget }) => {
          focusBeside(currentTarget.closest("li"));
          deleteDraft(row);
        }}
      >
        <Icon path="M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13M10 11v5M14 11v5" />
      </button>
    </li>
  );
});

/** The item is about to go away, and the focus must not go with it. */
function focusBeside(item: Element | null) {
  const beside = item?.nextElementSibling ?? item?.previousElementSibling;
  (beside?.querySelector("a") ?? document.querySelector("h1"))?.focus();
}
