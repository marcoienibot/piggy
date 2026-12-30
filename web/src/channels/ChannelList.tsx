import type { Service } from "../sync/db";
import { ChannelName } from "./ChannelName";
import {
  describeSame,
  type NamedChannel,
  SERVICE_NAMES,
  sameAccounts,
  useChannels,
} from "./useChannels";

/** Every account that Piggy can publish to, with what is wrong with it. */
export function ChannelList() {
  const channels = [...(useChannels()?.values() ?? [])].filter(({ state }) => state !== "gone");
  if (channels.length === 0) {
    return null;
  }
  return (
    <section className="panel" aria-label="Channels">
      <h2>Channels</h2>
      {sameAccounts(channels).map((group) => (
        <p key={group[0]?.id} className="warning">
          {describeSame(group)} Choose only one of them for a post, or it appears twice.
        </p>
      ))}
      {(["buffer", "postiz", "direct"] as Service[]).map((service) => (
        <ServiceChannels
          key={service}
          service={service}
          channels={channels.filter((channel) => channel.service === service)}
        />
      ))}
      <p className="muted">
        Something is missing? Add it in Buffer or Postiz, then use “Test and refresh”.
      </p>
    </section>
  );
}

function ServiceChannels(props: { service: Service; channels: NamedChannel[] }) {
  if (props.channels.length === 0) {
    return null;
  }
  const name = SERVICE_NAMES[props.service];
  return (
    <ul className="channels" aria-label={name}>
      {props.channels.map((channel) => (
        <li key={channel.id}>
          <ChannelName channel={channel} />
          {channel.state === "reconnect" && (
            <p className="error">
              {channel.note ??
                `${name} lost the access to this account. Reconnect it in ${name}, then refresh here.`}
            </p>
          )}
          {channel.state === "ready" && channel.note && <p className="muted">{channel.note}</p>}
        </li>
      ))}
    </ul>
  );
}
