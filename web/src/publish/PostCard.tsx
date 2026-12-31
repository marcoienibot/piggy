import { memo } from "react";
import { Link } from "react-router";
import { type Channels, channelOf, listed } from "../channels/useChannels";
import { previewOf, shortened } from "../drafts/preview";
import { Thumbnail } from "../drafts/Thumbnail";
import { mediaOf } from "../sync/segments";
import { describe, obstacleTo, toneOf } from "./describe";
import type { Progress } from "./progress";
import { formatTime } from "./time";
import type { PostWithProgress } from "./usePublishing";

interface Props {
  entry: PostWithProgress;
  channels: Channels;
  now: number;
}

/** A post in a list, with what became of it on some channels. A search keeps the cards that it finds. */
export const PostCard = memo(function PostCard({ entry, channels, now }: Props) {
  const { row, post, progress } = entry;
  // What went out can be different from the draft by now.
  const text = progress[0]?.content.segments.find(({ text }) => text.trim())?.text;
  const sent = progress[0]?.content.segments.flatMap(({ media }) => media)[0];
  const image = sent?.id ?? mediaOf(post.segments)[0];
  return (
    <li className="post-card">
      <Link className="draft-link" to={`/drafts/${row.id}`}>
        <span className="preview" dir="auto">
          {text ? shortened(text) : previewOf(post)}
        </span>
      </Link>
      {image && <Thumbnail id={image} alt={sent?.alt_text} />}
      <ul className="deliveries">
        {groupByFate(progress, channels, now).map((group) => {
          const [one] = group;
          const channel = channelOf(channels, one.channel);
          const obstacle = obstacleTo(one, channel);
          const named = group.map(({ channel }) => channelOf(channels, channel));
          return (
            <li key={one.channel}>
              <span className={`status ${toneOf(one, channel, now)}`}>
                {listed(named.map(({ label }) => label))}: {describe(one, channel, now)}
              </span>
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
              {one.url && (
                <a className="post-link" href={one.url} target="_blank" rel="noreferrer">
                  Open it on {named[0]?.platformName}
                </a>
              )}
            </li>
          );
        })}
      </ul>
    </li>
  );
});

/** Most posts have the same time on all channels, and nobody wants to read it five times. */
function groupByFate(
  progress: Progress[],
  channels: Channels,
  now: number,
): [Progress, ...Progress[]][] {
  const groups = new Map<string, [Progress, ...Progress[]]>();
  for (const one of progress) {
    const channel = channelOf(channels, one.channel);
    const fate = [describe(one, channel, now), toneOf(one, channel, now), obstacleTo(one, channel)];
    const key = JSON.stringify([fate, one.error, one.retry_at, one.url]);
    const group = groups.get(key);
    if (group) {
      group.push(one);
    } else {
      groups.set(key, [one]);
    }
  }
  return [...groups.values()];
}
