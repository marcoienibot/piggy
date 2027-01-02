import { useMemo } from "react";
import { Link } from "react-router";
import { isManual } from "../channels/manual";
import { type Channels, channelOf, type NamedChannel } from "../channels/useChannels";
import { EmptyPage } from "../EmptyPage";
import { Icon } from "../Icon";
import { ICONS } from "../icons";
import { NotLoaded } from "../NotLoaded";
import { PageHeading } from "../PageHeading";
import { Search } from "../search/Search";
import { useSearch } from "../search/useSearch";
import { dueAt } from "./lists";
import { freeSoon, takenBy } from "./nextFree";
import { PostCard } from "./PostCard";
import { hasStopped, isBlocked, isDueByHand, type Progress } from "./progress";
import { dayOf, formatDay, formatTimeOfDay, useNow } from "./time";
import { usePostingTimes } from "./useNextFree";
import type { PostWithProgress } from "./usePublishing";

interface Section {
  title: string;
  hint?: string;
  belongs: (progress: Progress, channel: NamedChannel, now: number) => boolean;
}

/** A post is in the first section that one of its channels belongs to. All others just wait for their time. */
const SECTIONS: Section[] = [
  {
    title: "Needs attention",
    hint: "There is a problem with these. Open one to decide.",
    belongs: (progress, channel) =>
      progress.state === "failed" ||
      (progress.state === "unknown" && !isManual(channel)) ||
      hasStopped(progress) ||
      (isBlocked(progress, channel) && !progress.canceling),
  },
  {
    title: "Time to post",
    hint: "You publish these by hand. Open one to get its text and files.",
    belongs: isDueByHand,
  },
  {
    title: "Waiting to be sent",
    hint: "These are only in this browser. They are sent when Piggy can be reached.",
    // The same goes for what the user said about the ones above.
    belongs: ({ state, resolving }) => state === "waiting" || resolving,
  },
  { title: "Going out", belongs: ({ due_at }, _, now) => due_at === null || due_at <= now },
];

export function ScheduledPage() {
  const now = useNow();
  const search = useSearch("scheduled");
  const times = usePostingTimes();
  const { all, shown, channels, found } = search;
  // From the posts of this page, so that a time is never free and taken at once.
  const free = useMemo(
    () =>
      all && times ? freeSoon(times, takenBy(all.flatMap(({ progress }) => progress)), now) : [],
    [all, times, now],
  );

  const isReady = channels !== undefined && shown !== undefined && times !== undefined;
  const isEmpty = all?.length === 0;
  if (isReady && isEmpty && free.length === 0) {
    return (
      <EmptyPage title="Scheduled" heading="Nothing scheduled">
        Posts waiting for their time will be listed here.
      </EmptyPage>
    );
  }
  return (
    <>
      <PageHeading title="Scheduled" isReady={isReady} />
      {search.isMissing && <NotLoaded />}
      {isReady && (
        <Search {...search}>
          {isEmpty && (
            <p className="muted">
              Nothing is scheduled. Choose a free time to write a post for it.
            </p>
          )}
          {SECTIONS.map((section, index) => (
            <SectionList
              key={section.title}
              section={section}
              entries={shown.filter(({ progress }) => sectionOf(progress, channels, now) === index)}
              {...{ channels, now }}
            />
          ))}
          {/* Also without any post, so that the focus stays on a free time when the first one comes. */}
          <Days
            entries={shown.filter(({ progress }) => sectionOf(progress, channels, now) === -1)}
            free={found ? [] : free}
            {...{ channels, now }}
          />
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

/** What goes out on each day, and the free times between that. */
function Days(props: {
  entries: PostWithProgress[];
  free: number[];
  channels: Channels;
  now: number;
}) {
  const { entries, free, channels, now } = props;
  const today = dayOf(now);
  const days = daysOf(entries, free).map(
    ([day, slots]) => [day, formatDay(day, today), slots] as const,
  );
  if (days.length === 0) {
    return null;
  }
  return (
    <section className="days-ahead" aria-label="Scheduled">
      {days.map(([day, name, slots]) => (
        <div key={day} className="post-section">
          <h2>{name}</h2>
          <ul className="drafts">
            {slots.map(({ time, entry }) =>
              entry ? (
                <PostCard key={entry.row.id} {...{ entry, channels, now, time }} />
              ) : (
                <FreeTime key={time} day={name} time={formatTimeOfDay(time)} seconds={time} />
              ),
            )}
          </ul>
        </div>
      ))}
    </section>
  );
}

function FreeTime({ day, time, seconds }: { day: string; time: string; seconds: number }) {
  return (
    <li>
      <Link
        className="free-time"
        to={`/drafts/new?at=${seconds}`}
        // In a list of links, nobody hears the heading with the day.
        aria-label={`${day}, ${time} · Free, new draft`}
      >
        {time} · Free
        <Icon path={ICONS.add} />
      </Link>
    </li>
  );
}

interface Slot {
  time: number;
  /** Nothing if the time is free. */
  entry?: PostWithProgress;
}

function daysOf(entries: PostWithProgress[], free: number[]) {
  const posts: Slot[] = entries.map((entry) => ({ time: dueAt(entry), entry }));
  const slots = [...posts, ...free.map((time) => ({ time }))].sort((a, b) => a.time - b.time);
  const days = new Map<number, Slot[]>();
  for (const slot of slots) {
    const day = dayOf(slot.time);
    const others = days.get(day);
    if (others) {
      others.push(slot);
    } else {
      days.set(day, [slot]);
    }
  }
  return [...days];
}

/** -1 if it belongs to none of them. */
function sectionOf(progress: Progress[], channels: Channels, now: number) {
  return SECTIONS.findIndex(({ belongs }) =>
    progress.some((one) => belongs(one, channelOf(channels, one.channel), now)),
  );
}
