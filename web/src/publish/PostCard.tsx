import { memo } from "react";
import { Link } from "react-router";
import { type Channels, channelOf, listed } from "../channels/useChannels";
import { shortened } from "../drafts/preview";
import { Thumbnail } from "../drafts/Thumbnail";
import { describe, obstacleTo, toneOf } from "./describe";
import type { Progress } from "./progress";
import { formatTime, formatTimeOfDay } from "./time";
import type { PostWithProgress } from "./usePublishing";

interface Props {
  entry: PostWithProgress;
  channels: Channels;
  now: number;
  /** When it goes out, for a list that has the day above it. */
  time?: number;
}

/** A post in a list, with what became of it on some channels. A search keeps the cards that it finds. */
export const PostCard = memo(function PostCard({ entry, channels, now, time }: Props) {
  const { row, progress } = entry;
  // What went out can be different from the draft by now.
  const segments = progress.flatMap(({ content }) => content.segments);
  const text = segments.find(({ text }) => text.trim())?.text ?? "No text";
  const image = segments.flatMap(({ media }) => media)[0];
  return (
    <li className="post-card">
      <Link className="draft-link" to={`/drafts/${row.id}`}>
        {time !== undefined && <strong>{formatTimeOfDay(time)} </strong>}
        <span className="preview" dir="auto">
          {shortened(text)}
        </span>
      </Link>
      {image && <Thumbnail id={image.id} alt={image.alt_text} />}
      <ul className="deliveries">
        {groupByFate(progress, channels, now).map((group) => {
          const [one] = group;
          const channel = channelOf(channels, one.channel);
          const obstacle = obstacleTo(one, channel);
          const named = group.map(({ channel }) => channelOf(channels, channel));
          const names = listed(named.map(({ label }) => label));
          const fate = describe(one, channel, now, time);
          return (
            <li key={one.channel}>
              {/* Next to its time, a post needs no word for that. */}
              {fate === "Scheduled" ? (
                <span className="muted">{names}</span>
              ) : (
                <span className={`status ${toneOf(one, channel, now)}`}>
                  {names}: {fate}
                </span>
              )}
              {obstacle ? (
                <span className="error">{obstacle}</span>
              ) : (
                one.error && <span>{one.error}</span>
              )}
              {one.retry_at !== null && one.retry_at > now && (
                <span className="muted">
                  It can be tried again after {formatTime(one.retry_at)}.
                </span>
              )}
              <PostLinks group={group} channels={channels} />
            </li>
          );
        })}
      </ul>
    </li>
  );
});

/** An account only needs its name if another one of the group is on the same platform. */
function PostLinks({ group, channels }: { group: Progress[]; channels: Channels }) {
  const platforms = group.map(({ channel }) => channelOf(channels, channel).platformName);
  const links = group.flatMap(({ channel, url }) =>
    url ? [{ ...channelOf(channels, channel), url }] : [],
  );
  return (
    links.length > 0 && (
      <div className="post-links">
        {links.map(({ id, platformName, label, url }) => (
          <a key={id} className="post-link" href={url} target="_blank" rel="noreferrer">
            Open on{" "}
            {platforms.indexOf(platformName) === platforms.lastIndexOf(platformName)
              ? platformName
              : label}
          </a>
        ))}
      </div>
    )
  );
}

/** Most posts have the same time on all channels, and nobody wants to read it five times. Only their links differ. */
function groupByFate(
  progress: Progress[],
  channels: Channels,
  now: number,
): [Progress, ...Progress[]][] {
  const groups = new Map<string, [Progress, ...Progress[]]>();
  for (const one of progress) {
    const channel = channelOf(channels, one.channel);
    const fate = [describe(one, channel, now), toneOf(one, channel, now), obstacleTo(one, channel)];
    const key = JSON.stringify([fate, one.error, one.retry_at]);
    const group = groups.get(key);
    if (group) {
      group.push(one);
    } else {
      groups.set(key, [one]);
    }
  }
  return [...groups.values()];
}
