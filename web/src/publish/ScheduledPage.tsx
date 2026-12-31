import { type Channels, channelOf, type NamedChannel } from "../channels/useChannels";
import { EmptyPage } from "../EmptyPage";
import { PageHeading } from "../PageHeading";
import { Search } from "../search/Search";
import { useSearch } from "../search/useSearch";
import { PostCard } from "./PostCard";
import { hasStopped, isBlocked, type Progress } from "./progress";
import { useNow } from "./time";
import type { PostWithProgress } from "./usePublishing";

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
  const now = useNow();
  const search = useSearch("scheduled");
  const { all, shown, channels } = search;

  if (all?.length === 0) {
    return (
      <EmptyPage title="Scheduled" heading="Nothing scheduled">
        Posts waiting for their time will be listed here.
      </EmptyPage>
    );
  }
  const isReady = channels !== undefined && shown !== undefined;
  return (
    <>
      <PageHeading title="Scheduled" isReady={isReady} />
      {isReady && (
        <Search {...search}>
          {SECTIONS.map((section, index) => (
            <SectionList
              key={section.title}
              section={section}
              entries={shown.filter(({ progress }) => sectionOf(progress, channels, now) === index)}
              {...{ channels, now }}
            />
          ))}
        </Search>
      )}
    </>
  );
}

function SectionList(props: {
  section: Section;
  entries: PostWithProgress[];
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
        {entries.map((entry) => (
          <PostCard key={entry.row.id} {...{ entry, channels, now }} />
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
