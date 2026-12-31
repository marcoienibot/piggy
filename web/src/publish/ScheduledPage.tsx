import { type Channels, channelOf, type NamedChannel, useChannels } from "../channels/useChannels";
import { EmptyPage } from "../EmptyPage";
import { PageHeading } from "../PageHeading";
import { PostCard } from "./PostCard";
import { hasStopped, isBlocked, isOpen, needsAttention, type Progress } from "./progress";
import { useNow } from "./time";
import { type PostWithProgress, usePosts } from "./usePublishing";

interface Section {
  title: string;
  hint?: string;
  belongs: (progress: Progress, channel: NamedChannel, now: number) => boolean;
}

/** A post is in the first section that one of its channels belongs to. */
const SECTIONS: Section[] = [
  {
    title: "Needs attention",
    hint: "There is a problem with these. Open one to decide.",
    belongs: (progress, channel) =>
      progress.state === "failed" ||
      progress.state === "unknown" ||
      hasStopped(progress) ||
      (isBlocked(progress, channel) && !progress.canceling),
  },
  {
    title: "Waiting to be sent",
    hint: "These are only in this browser. They are sent when Piggy can be reached.",
    belongs: ({ state }) => state === "waiting",
  },
  { title: "Going out", belongs: ({ due_at }, _, now) => due_at === null || due_at <= now },
  { title: "Scheduled", belongs: () => true },
];

export function ScheduledPage() {
  const channels = useChannels();
  const posts = usePosts();
  const now = useNow();
  const entries = posts?.flatMap((entry) => {
    const { post, progress } = entry;
    const current = progress.filter((one) => isOpen(one) || needsAttention(one, post));
    return current.length > 0 ? [{ entry, progress: current }] : [];
  });
  entries?.sort((a, b) => dueOf(a) - dueOf(b));

  if (entries?.length === 0) {
    return (
      <EmptyPage title="Scheduled" heading="Nothing scheduled">
        Posts waiting for their time will be listed here.
      </EmptyPage>
    );
  }
  const isReady = channels !== undefined && entries !== undefined;
  return (
    <>
      <PageHeading title="Scheduled" isReady={isReady} />
      {isReady &&
        SECTIONS.map((section, index) => (
          <SectionList
            key={section.title}
            section={section}
            entries={entries.filter(({ progress }) => sectionOf(progress, channels, now) === index)}
            {...{ channels, now }}
          />
        ))}
    </>
  );
}

interface Entry {
  entry: PostWithProgress;
  progress: Progress[];
}

function SectionList(props: {
  section: Section;
  entries: Entry[];
  channels: Channels;
  now: number;
}) {
  const { section, entries, channels, now } = props;
  if (entries.length === 0) {
    return null;
  }
  return (
    <section className="post-section" aria-label={section.title}>
      <h2>{section.title}</h2>
      {section.hint && <p className="muted">{section.hint}</p>}
      <ul className="drafts">
        {entries.map(({ entry, progress }) => (
          <PostCard key={entry.row.id} {...{ entry, progress, channels, now }} />
        ))}
      </ul>
    </section>
  );
}

function sectionOf(progress: Progress[], channels: Channels, now: number) {
  return SECTIONS.findIndex(({ belongs }) =>
    progress.some((one) => belongs(one, channelOf(channels, one.channel), now)),
  );
}

/** What goes out at once comes before everything that has a time. */
function dueOf({ progress }: Entry) {
  return Math.min(...progress.map(({ due_at }) => due_at ?? 0));
}
