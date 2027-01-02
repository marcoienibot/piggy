import { Icon } from "../Icon";
import { LOGOS } from "./logos";
import { isManual } from "./manual";
import { type NamedChannel, wayOf } from "./useChannels";

/** The platform and the account, with a mark to find it at a glance. */
export function ChannelName({ channel }: { channel: NamedChannel }) {
  const { network, platformName, name, handle, service, state } = channel;
  const facts = [
    name,
    handle && handle !== name && `@${handle}`,
    (service !== "direct" || isManual(channel)) && wayOf(channel),
  ];
  return (
    <span className="channel-name">
      <PlatformMark network={network} name={platformName} />
      <span>
        <strong>{platformName}</strong>
        <span className="muted">
          {state === "gone" && !name ? "" : facts.filter(Boolean).join(" · ")}
        </span>
      </span>
    </span>
  );
}

/** The logo of a network, or its first letters. Put the name next to it: nobody hears the mark, and not everybody knows it. */
export function PlatformMark({ network, name }: { network: string; name: string }) {
  const logo = LOGOS[network];
  return (
    <span className="platform-mark" aria-hidden="true">
      {logo ? <Icon path={logo} /> : name.slice(0, 2)}
    </span>
  );
}
