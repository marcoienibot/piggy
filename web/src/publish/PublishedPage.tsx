import { EmptyPage } from "../EmptyPage";
import { NotLoaded } from "../NotLoaded";
import { PageHeading } from "../PageHeading";
import { Search } from "../search/Search";
import { useSearch } from "../search/useSearch";
import { PostCard } from "./PostCard";
import { useNow } from "./time";

export function PublishedPage() {
  const now = useNow();
  const search = useSearch("published");
  const { all, shown, channels } = search;

  if (all?.length === 0) {
    return (
      <EmptyPage title="Published" heading="Nothing published yet">
        Posts that went out will be listed here.
      </EmptyPage>
    );
  }
  const isReady = channels !== undefined && shown !== undefined;
  return (
    <>
      <PageHeading title="Published" isReady={isReady} />
      {search.isMissing && <NotLoaded />}
      {isReady && (
        <Search {...search}>
          <ul className="drafts">
            {shown.map((entry) => (
              <PostCard key={entry.row.id} {...{ entry, channels, now }} />
            ))}
          </ul>
        </Search>
      )}
    </>
  );
}
