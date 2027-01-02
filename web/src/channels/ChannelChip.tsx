import type { ComponentProps } from "react";
import { PlatformMark } from "./ChannelName";
import type { NamedChannel } from "./useChannels";

/** The checkbox that chooses a channel. */
export function ChannelChip(props: { channel: NamedChannel } & ComponentProps<"input">) {
  const { channel, ...input } = props;
  return (
    <label className="chip">
      <input type="checkbox" {...input} />
      <PlatformMark network={channel.network} name={channel.platformName} />
      <span>
        {channel.platformName} <span className="muted">{channel.account}</span>
      </span>
    </label>
  );
}
