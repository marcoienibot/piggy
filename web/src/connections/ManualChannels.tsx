import { useRef, useState } from "react";
import { flushSync } from "react-dom";
import { ChannelName } from "../channels/ChannelName";
import { isManual, MANUAL_NETWORKS } from "../channels/manual";
import { type NamedChannel, useChannels } from "../channels/useChannels";
import { useAction } from "../useAction";
import { countWaitingPosts } from "./Accounts";
import { addManual, removeManual } from "./api";
import { Removal } from "./Connected";
import { type Login, LoginForm } from "./LoginForm";
import { NetworkChoice } from "./NetworkChoice";
import { NextStep } from "./NextStep";

const NAME: Login = {
  fields: [{ name: "name", label: "Name of your account or page", kind: "text" }],
  Steps: () => null,
};

/** The channels on which the user publishes by hand. Piggy needs no login for them, and sync brings them. */
export function ManualChannels() {
  const all = [...(useChannels()?.values() ?? [])];
  const channels = all.filter((channel) => isManual(channel) && channel.state !== "gone");
  const [isAdding, setIsAdding] = useState(false);
  /** The last one that the user has added here. */
  const [added, setAdded] = useState<string>();
  const heading = useRef<HTMLHeadingElement>(null);

  /** The button that was used goes away, and the focus must not get lost with it. */
  function show(isAdding: boolean) {
    flushSync(() => setIsAdding(isAdding));
    heading.current?.focus();
  }

  return (
    <section className="panel" aria-label="By hand">
      <h3 ref={heading} tabIndex={-1}>
        By hand
      </h3>
      <p>
        You publish on LinkedIn, X or Instagram yourself, without another service. Piggy checks the
        post for you, tells you when it is time, and then has the text and the files ready.
      </p>
      {added && (
        <NextStep what="this channel" isReady={channels.some((channel) => channel.id === added)} />
      )}
      {channels.length > 0 && (
        <ul className="manual-channels">
          {channels.map((channel) => (
            <ManualChannel
              key={channel.id}
              channel={channel}
              onRemoved={() => {
                setAdded(undefined);
                heading.current?.focus();
              }}
            />
          ))}
        </ul>
      )}
      {isAdding ? (
        <NewChannel
          onAdded={(channel) => {
            setAdded(channel);
            show(false);
          }}
          onCancel={() => show(false)}
        />
      ) : (
        <button type="button" className="button secondary" onClick={() => show(true)}>
          Add channel
        </button>
      )}
    </section>
  );
}

function NewChannel(props: { onAdded: (channel: string) => void; onCancel: () => void }) {
  const [network, setNetwork] = useState<(typeof MANUAL_NETWORKS)[number]>(MANUAL_NETWORKS[0]);
  return (
    <>
      <NetworkChoice
        name="manual-network"
        networks={MANUAL_NETWORKS}
        chosen={network}
        onChoose={setNetwork}
      />
      <LoginForm
        login={NAME}
        action="Add"
        onSubmit={async ({ name = "" }, signal) =>
          props.onAdded(await addManual(network.id, name, signal))
        }
        onCancel={props.onCancel}
      />
    </>
  );
}

function ManualChannel({ channel, onRemoved }: { channel: NamedChannel; onRemoved: () => void }) {
  const { id, label } = channel;
  const [isRemoving, setIsRemoving] = useState(false);
  const { busy, error, run } = useAction();
  const item = useRef<HTMLLIElement>(null);

  function show(isRemoving: boolean) {
    setIsRemoving(isRemoving);
    item.current?.focus();
  }

  return (
    <li ref={item} tabIndex={-1} aria-label={label}>
      <ChannelName channel={channel} />
      <p role="alert" className="error">
        {error}
      </p>
      {isRemoving ? (
        <Removal
          name={label}
          busy={busy}
          countPosts={() => countWaitingPosts(id)}
          warning={warningFor}
          onRemove={() =>
            run(async () => {
              await removeManual(id);
              onRemoved();
            })
          }
          onKeep={() => show(false)}
        />
      ) : (
        <button type="button" className="button secondary" onClick={() => show(true)}>
          Remove
        </button>
      )}
    </li>
  );
}

function warningFor(waiting: number) {
  return (
    <>
      You cannot choose it for a post until you add it again.{" "}
      {waiting > 0 && (
        <strong>
          {waiting === 1
            ? "1 post waits in Piggy for this channel. You do not hear of it when it is time unless you add the channel again before."
            : `${waiting} posts wait in Piggy for this channel. You do not hear of them when it is time unless you add the channel again before.`}
        </strong>
      )}
    </>
  );
}
