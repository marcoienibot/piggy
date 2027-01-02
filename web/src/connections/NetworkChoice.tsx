import type { ReactNode } from "react";
import { PlatformMark } from "../channels/ChannelName";

/** The networks on which the user can add something. */
export function NetworkChoice<T extends { id: string; name: string }>(props: {
  /** Tells it from the others on the page. */
  name: string;
  networks: readonly T[];
  chosen: T;
  isDisabled?: boolean;
  onChoose: (network: T) => void;
  children?: ReactNode;
}) {
  const { name, networks, chosen, isDisabled, onChoose, children } = props;
  return (
    <fieldset disabled={isDisabled}>
      <legend>Network</legend>
      <div className="chips">
        {networks.map((one) => (
          <label key={one.id} className="chip">
            <input
              type="radio"
              name={name}
              checked={one === chosen}
              onChange={() => onChoose(one)}
            />
            <PlatformMark network={one.id} name={one.name} />
            {one.name}
          </label>
        ))}
      </div>
      {children}
    </fieldset>
  );
}
