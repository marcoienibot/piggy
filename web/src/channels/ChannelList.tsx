import { useRules } from "../rules/useRules";
import type { Service } from "../sync/db";
import { ChannelName } from "./ChannelName";
import {
  describeSame,
  listed,
  type NamedChannel,
  SERVICE_NAMES,
  sameAccounts,
  useChannels,
} from "./useChannels";

/** What Buffer and Postiz can publish to, with what is wrong with it. */
export function ChannelList() {
  const { rules } = useRules();
  const channels = [...(useChannels()?.values() ?? [])].filter(({ state }) => state !== "gone");
  const services = (["buffer", "postiz"] as Service[]).filter((service) =>
    channels.some((channel) => channel.service === service),
  );
  if (services.length === 0) {
    return null;
  }
  const names = listed(services.map((service) => SERVICE_NAMES[service]));
  return (
    <section className="panel" aria-label={`Channels in ${names}`}>
      <h2>Channels in {names}</h2>
      {describeSame(sameAccounts(channels, rules)).map((sentence) => (
        <p key={sentence} className="warning">
          {sentence} Choose only one of them for a post, or it appears twice.
        </p>
      ))}
      {services.map((service) => (
        <ServiceChannels
          key={service}
          service={service}
          channels={channels.filter((channel) => channel.service === service)}
        />
      ))}
      <p className="muted">Something is missing? Add it there, then use “Test and refresh”.</p>
    </section>
  );
}

function ServiceChannels(props: { service: Service; channels: NamedChannel[] }) {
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
