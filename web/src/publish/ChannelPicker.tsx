import { Link } from "react-router";
import { PlatformMark } from "../channels/ChannelName";
import { type Channels, channelOf, type NamedChannel } from "../channels/useChannels";
import type { Rules } from "../rules/useRules";
import { db, type Post, type Settings } from "../sync/db";
import { addChannel, inOrder, removeChannel } from "../sync/mutations";
import { isLive, type Progress } from "./progress";
import { initialSettings } from "./settings/fields";

/** Where the post should go. */
export function ChannelPicker(props: {
  id: string;
  post: Post;
  channels: Channels;
  progress: Progress[];
  rules?: Rules;
  /** Gets what the channel starts with. */
  onAdd: (channel: NamedChannel, settings: Settings) => void;
}) {
  const { id, post, channels, progress, rules } = props;
  const known = [...channels.values()].filter(({ state }) => state !== "gone");
  const others = post.channels.filter((channel) => !known.some(({ id }) => id === channel));
  const all = [...known, ...others.map((channel) => channelOf(channels, channel))];
  if (all.length === 0) {
    return (
      <p className="muted">
        To publish this, connect Buffer or Postiz in the <Link to="/settings">settings</Link>.
      </p>
    );
  }

  function toggle(channel: NamedChannel, isSelected: boolean) {
    const settings = initialSettings(rules, channel);
    if (isSelected) {
      props.onAdd(channel, settings);
    }
    inOrder(() =>
      isSelected ? addChannel(db, id, channel.id, settings) : removeChannel(db, id, channel.id),
    ).catch(console.error);
  }

  return (
    <fieldset>
      <legend>Channels</legend>
      <div className="picker">
        {all.map((channel) => {
          const isDone = progress.some((one) => one.channel === channel.id && isLive(one));
          return (
            <label key={channel.id} className="chip">
              <input
                type="checkbox"
                checked={isDone || post.channels.includes(channel.id)}
                disabled={isDone}
                onChange={({ currentTarget }) => toggle(channel, currentTarget.checked)}
              />
              <PlatformMark name={channel.platformName} />
              <span>
                {channel.platformName} <span className="muted">{channel.account}</span>
              </span>
            </label>
          );
        })}
      </div>
    </fieldset>
  );
}
