import { type Channels, channelOf, listed } from "../channels/useChannels";
import type { Progress } from "./progress";
import { lookOf, Texts } from "./Texts";

/** The texts and files that go out, went out or did not get out. */
export function OutgoingView({ progress, channels }: { progress: Progress[]; channels: Channels }) {
  const groups = groupByText(progress);
  return groups.map((group) => {
    const names = listed(group.map(({ channel }) => channelOf(channels, channel).label));
    return (
      <Texts
        key={group[0].channel}
        name={`Text for ${names}`}
        title={groups.length > 1 ? names : undefined}
        segments={group[0].content.segments}
      />
    );
  });
}

/** The channels that get the same are shown once. */
function groupByText(progress: Progress[]): [Progress, ...Progress[]][] {
  const groups = new Map<string, [Progress, ...Progress[]]>();
  for (const one of progress) {
    const key = lookOf(one.content.segments);
    const group = groups.get(key);
    if (group) {
      group.push(one);
    } else {
      groups.set(key, [one]);
    }
  }
  return [...groups.values()];
}
