import { useId, useRef, useState } from "react";
import { SERVICE_NAMES, useChannelStates, useChannels } from "../channels/useChannels";
import { isOpen } from "../publish/progress";
import { db, type Row, rowsOf, view } from "../sync/db";
import { useLoaded } from "../useLoaded";
import { type Connection, connect, disconnect, getConnections, refresh, type Service } from "./api";
import { Connected } from "./Connected";
import { Loading } from "./Loading";
import { LoginForm, type Values } from "./LoginForm";
import { ManualChannels } from "./ManualChannels";
import { NextStep } from "./NextStep";
import { SERVICES } from "./services";

/** For the networks that Piggy cannot publish to by itself: Buffer, Postiz, or the user. */
export function Connections() {
  const { value: known, error, load, change } = useLoaded(getConnections, useChannelStates());
  const titleId = useId();
  const heading = useRef<HTMLHeadingElement>(null);

  return (
    <section className="services" aria-labelledby={titleId}>
      <h2 ref={heading} id={titleId} tabIndex={-1}>
        Other networks (optional)
      </h2>
      <p className="muted">
        Piggy cannot publish to X, LinkedIn, Instagram and some others by itself. Buffer and Postiz
        can, and Piggy can hand your posts to them. Or you publish there by hand, with the help of
        Piggy. For the accounts above, you need none of this.
      </p>
      <ManualChannels />
      {known &&
        (["buffer", "postiz"] as const).map((service) => (
          <ServicePanel
            key={service}
            service={service}
            connection={known[service]}
            onChange={(connection) => change((known) => ({ ...known, [service]: connection }))}
          />
        ))}
      {(!known || error) && (
        <div className="panel">
          <Loading error={error} heading={heading} onRetry={load} />
        </div>
      )}
    </section>
  );
}

function ServicePanel(props: {
  service: Service;
  connection: Connection | null;
  onChange: (connection: Connection | null) => void;
}) {
  const { service, connection, onChange } = props;
  const [isAdding, setIsAdding] = useState(false);
  /** The user has just connected it. */
  const [isNew, setIsNew] = useState(false);
  const channels = [...(useChannels()?.values() ?? [])];
  const heading = useRef<HTMLHeadingElement>(null);
  const name = SERVICE_NAMES[service];

  /** The button that was used goes away, and the focus must not get lost with it. */
  function show(isAdding: boolean) {
    setIsAdding(isAdding);
    heading.current?.focus();
  }

  const form = (close: () => void) => (
    <LoginForm
      login={SERVICES[service]}
      known={connection}
      onSubmit={async (values: Values, signal) => {
        onChange(await connect(service, values, signal));
        setIsNew(isNew || !connection);
        close();
      }}
      onCancel={close}
    />
  );

  return (
    <section className="panel" aria-label={name}>
      <h3 ref={heading} tabIndex={-1}>
        {name}
      </h3>
      {connection && isNew && (
        <NextStep
          what={`the channels of ${name}`}
          isReady={
            !connection.error &&
            channels.some((channel) => channel.service === service && channel.state === "ready")
          }
        />
      )}
      {connection ? (
        <Connected
          name={name}
          secret="key"
          where={[connection.account, connection.url].filter(Boolean).join(", ")}
          checkedAt={connection.checked_at}
          problem={connection.error}
          hint={
            connection.channels === 0 &&
            !connection.error &&
            `Piggy found no accounts in ${name} that it can publish to. Add one there, then use “Refresh”.`
          }
          heading={heading}
          countPosts={() => countOpenPosts(service)}
          removal={(open) => <Removal {...{ service, open }} />}
          form={form}
          onRefresh={async () => onChange(await refresh(service))}
          onRemove={async () => {
            await disconnect(service);
            onChange(null);
            show(false);
          }}
        />
      ) : (
        <>
          <p>{SERVICES[service].goodFor}</p>
          {isAdding ? (
            form(() => show(false))
          ) : (
            <button type="button" className="button secondary" onClick={() => show(true)}>
              Connect {name}
            </button>
          )}
        </>
      )}
    </section>
  );
}

function Removal({ service, open }: { service: Service; open: number }) {
  const name = SERVICE_NAMES[service];
  return (
    <>
      Piggy forgets the key, and you cannot publish through {name} until you connect it again.{" "}
      {open > 0 && (
        <strong>
          {open === 1 ? "1 post is" : `${open} posts are`} still on the way there. {name} publishes
          what it has, but Piggy can neither take it back nor tell you what became of it.
        </strong>
      )}
    </>
  );
}

/** How many posts the service still has to publish. */
async function countOpenPosts(service: Service) {
  const channels = (await rowsOf(db, "channel").toArray()) as Row<"channel">[];
  const ids = channels.filter((row) => view(row)?.service === service).map(({ id }) => id);
  const deliveries = (await rowsOf(db, "delivery").toArray()) as Row<"delivery">[];
  const open = deliveries.map(view).filter((delivery) => delivery && isOpen(delivery));
  const there = open.filter((delivery) => delivery && ids.includes(delivery.channel));
  return new Set(there.map((delivery) => delivery?.post)).size;
}
