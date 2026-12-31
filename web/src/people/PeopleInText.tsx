import type { NamedChannel } from "../channels/useChannels";
import type { Segment } from "../sync/db";
import { inText } from "./names";
import { describeTexts, type PostRules } from "./people";

/** Who the channels get instead of the names in a text. */
export function PeopleInText(props: {
  rules: PostRules;
  segments: Segment[];
  channels: NamedChannel[];
}) {
  const { rules, segments, channels } = props;
  const people = new Map<string, { text: string; network: string }[]>();
  for (const { platform, platformName: network } of channels) {
    for (const segment of segments) {
      for (const { name, text } of rules.writeOut(segment.text, platform).people) {
        const texts = people.get(name) ?? [];
        texts.push({ text, network });
        people.set(name, texts);
      }
    }
  }
  return (
    people.size > 0 && (
      <ul className="people-in-text muted" aria-label="People in this text">
        {[...people].map(([name, texts]) => (
          <li key={name}>
            <strong>{inText(name)}</strong>: {describeTexts(texts)}
          </li>
        ))}
      </ul>
    )
  );
}
