import { useLiveQuery } from "dexie-react-hooks";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { SERVICE_NAMES } from "../channels/useChannels";
import { isOpen } from "../publish/progress";
import { db, type Row, rowsOf, view } from "../sync/db";
import { useAction } from "../useAction";
import {
  type Connection,
  connect,
  disconnect,
  getConnections,
  type Connections as Known,
  refresh,
  type Service,
} from "./api";
import { Connected } from "./Connected";
import { Loading } from "./Loading";
import { LoginForm, type Values } from "./LoginForm";
import { SERVICES } from "./services";

/** Buffer and Postiz, for the networks that Piggy cannot publish to by itself. */
export function Connections() {
  const [known, setKnown] = useState<Known>();
  const { error, run } = useAction();
  const titleId = useId();

  // biome-ignore lint/correctness/useExhaustiveDependencies: `run` only keeps a second one from starting
  const load = useCallback(() => run(async () => setKnown(await getConnections())), []);
  useEffect(() => {
    load();
  }, [load]);

  return (
    <section className="services" aria-labelledby={titleId}>
      <h2 id={titleId}>Other networks (optional)</h2>
      <p className="muted">
        Piggy cannot publish to X, LinkedIn, Instagram and some others by itself. Buffer and Postiz
        can, and Piggy can hand your posts to them. For the accounts above, you need neither.
      </p>
      {known ? (
        (["buffer", "postiz"] as const).map((service) => (
          <ServicePanel
            key={service}
            service={service}
            connection={known[service]}
            onChange={(connection) =>
              setKnown((known) => known && { ...known, [service]: connection })
            }
          />
        ))
      ) : (
        <div className="panel">
          <Loading error={error} onRetry={load} />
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
      known={connection?.url ? { url: connection.url } : undefined}
      onSubmit={async (values: Values) => {
        onChange(await connect(service, values));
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
      {connection ? (
        <Connected
          name={name}
          secret="key"
          where={[connection.account, connection.url].filter(Boolean).join(", ")}
          checkedAt={connection.checked_at}
          problem={connection.error}
          heading={heading}
          removal={<Removal service={service} />}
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

function Removal({ service }: { service: Service }) {
  const open = useOpenPosts(service);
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
function useOpenPosts(service: Service) {
  const count = useLiveQuery(async () => {
    const channels = (await rowsOf(db, "channel").toArray()) as Row<"channel">[];
    const ids = channels.filter((row) => view(row)?.service === service).map(({ id }) => id);
    const deliveries = (await rowsOf(db, "delivery").toArray()) as Row<"delivery">[];
    const open = deliveries.map(view).filter((delivery) => delivery && isOpen(delivery));
    const there = open.filter((delivery) => delivery && ids.includes(delivery.channel));
    return new Set(there.map((delivery) => delivery?.post)).size;
  }, [service]);
  return count ?? 0;
}
