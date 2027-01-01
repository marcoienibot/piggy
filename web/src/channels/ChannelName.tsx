import { isManual } from "./manual";
import { type NamedChannel, wayOf } from "./useChannels";

/** The platform and the account, with a mark to find it at a glance. */
export function ChannelName({ channel }: { channel: NamedChannel }) {
  const { platformName, name, handle, service, state } = channel;
  const facts = [
    name,
    handle && handle !== name && `@${handle}`,
    (service !== "direct" || isManual(channel)) && wayOf(channel),
  ];
  return (
    <span className="channel-name">
      <PlatformMark name={platformName} />
      <span>
        <strong>{platformName}</strong>
        <span className="muted">
          {state === "gone" && !name ? "" : facts.filter(Boolean).join(" · ")}
        </span>
      </span>
    </span>
  );
}

/** The logos belong to the platforms, and the pictures of the accounts are on servers of others. */
export function PlatformMark({ name }: { name: string }) {
  return (
    <span className="platform-mark" aria-hidden="true">
      {name.slice(0, 2)}
    </span>
  );
}
