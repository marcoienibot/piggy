import { useChannels } from "../channels/useChannels";
import { EmptyPage } from "../EmptyPage";
import { PageHeading } from "../PageHeading";
import { PostCard } from "./PostCard";
import { isLive, needsAttention } from "./progress";
import { useNow } from "./time";
import { type PostWithProgress, usePosts } from "./usePublishing";

export function PublishedPage() {
  const channels = useChannels();
  const now = useNow();
  const posts = usePosts()?.filter((entry) => publishedAt(entry) !== null);
  posts?.sort((a, b) => (publishedAt(b) ?? 0) - (publishedAt(a) ?? 0));

  if (posts?.length === 0) {
    return (
      <EmptyPage title="Published" heading="Nothing published yet">
        Posts that went out will be listed here.
      </EmptyPage>
    );
  }
  const isReady = channels !== undefined && posts !== undefined;
  return (
    <>
      <PageHeading title="Published" isReady={isReady} />
      {isReady && (
        <ul className="drafts">
          {posts.map((entry) => {
            const { row, post } = entry;
            const progress = entry.progress.filter(
              (one) => isLive(one) || needsAttention(one, post),
            );
            return <PostCard key={row.id} {...{ entry, progress, channels, now }} />;
          })}
        </ul>
      )}
    </>
  );
}

/** When a post first got to a channel. `null` if it did not. */
function publishedAt({ progress }: PostWithProgress): number | null {
  const published = progress.filter(({ state }) => state === "published");
  const times = published.map(({ published_at, due_at }) => published_at ?? due_at ?? 0);
  return times.length > 0 ? Math.max(...times) : null;
}
