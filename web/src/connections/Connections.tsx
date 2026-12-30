import { useLiveQuery } from "dexie-react-hooks";
import { useCallback, useEffect, useRef, useState } from "react";
import { SERVICE_NAMES } from "../channels/useChannels";
import { isOpen } from "../publish/progress";
import { formatTime } from "../publish/time";
import { db, type Row, rowsOf, view } from "../sync/db";
import { useAction } from "../useAction";
import {
  type Connection,
  disconnect,
  getConnections,
  type Connections as Known,
  refresh,
  type Service,
} from "./api";
import { ConnectForm } from "./ConnectForm";

const SERVICES: Service[] = ["buffer", "postiz"];

/** The accounts at Buffer and Postiz that Piggy publishes with. */
export function Connections() {
  const [known, setKnown] = useState<Known>();
  const { error, run } = useAction();

  // biome-ignore lint/correctness/useExhaustiveDependencies: `run` only keeps a second one from starting
  const load = useCallback(() => run(async () => setKnown(await getConnections())), []);
  useEffect(() => {
    load();
  }, [load]);

  if (!known) {
    return (
      <section className="panel">
        <h2>Connections</h2>
        {error ? (
          <>
            <p role="alert" className="error">
              {error}
            </p>
            <button type="button" className="button secondary" onClick={load}>
              Try again
            </button>
          </>
        ) : (
          <p className="muted">Loading…</p>
        )}
      </section>
    );
  }
  return SERVICES.map((service) => (
    <ServicePanel
      key={service}
      service={service}
      connection={known[service]}
      onChange={(connection) => setKnown((known) => known && { ...known, [service]: connection })}
    />
  ));
}

type Mode = "show" | "replace" | "remove";

function ServicePanel(props: {
  service: Service;
  connection: Connection | null;
  onChange: (connection: Connection | null) => void;
}) {
  const { service, connection, onChange } = props;
  const [mode, setMode] = useState<Mode>("show");
  const { busy, error, run } = useAction();
  const heading = useRef<HTMLHeadingElement>(null);
  const name = SERVICE_NAMES[service];

  /** The button that was used goes away, and the focus must not get lost with it. */
  function show(mode: Mode) {
    setMode(mode);
    heading.current?.focus();
  }

  function change(connection: Connection | null) {
    onChange(connection);
    show("show");
  }

  return (
    <section className="panel" aria-label={name} aria-busy={busy}>
      <h2 ref={heading} tabIndex={-1}>
        {name}
      </h2>
      {connection ? <Facts connection={connection} /> : <Introduction service={service} />}
      <p role="alert" className="error">
        {error}
      </p>
      {(!connection || mode === "replace") && (
        <ConnectForm
          service={service}
          url={connection?.url ?? ""}
          onConnected={change}
          onCancel={connection ? () => show("show") : undefined}
        />
      )}
      {connection && mode === "remove" && (
        <Removal
          service={service}
          busy={busy}
          onRemove={() =>
            run(async () => {
              await disconnect(service);
              change(null);
            })
          }
          onKeep={() => show("show")}
        />
      )}
      {connection && mode === "show" && (
        <div className="actions">
          <button
            type="button"
            className="button secondary"
            onClick={() => run(async () => onChange(await refresh(service)))}
          >
            {busy ? "Asking…" : "Test and refresh"}
          </button>
          <button
            type="button"
            className="button secondary"
            disabled={busy}
            onClick={() => show("replace")}
          >
            Replace the key
          </button>
          <button
            type="button"
            className="button secondary"
            disabled={busy}
            onClick={() => show("remove")}
          >
            Remove
          </button>
        </div>
      )}
    </section>
  );
}

function Introduction({ service }: { service: Service }) {
  return service === "buffer" ? (
    <p>
      Publishes through your Buffer account. Create a key in the{" "}
      <a href="https://publish.buffer.com/settings/api" target="_blank" rel="noreferrer">
        API settings of Buffer
      </a>{" "}
      with these permissions: <code>account:read</code>, <code>posts:read</code>,{" "}
      <code>posts:write</code> and <code>assets:write</code>.
    </p>
  ) : (
    <p>
      Publishes through a Postiz server, also one of your own. In Postiz, open Settings, then
      Developers, and copy the key of the public API.
    </p>
  );
}

function Facts({ connection }: { connection: Connection }) {
  const { account, url, checked_at, error } = connection;
  const where = [account, url].filter(Boolean).join(", ");
  return (
    <>
      <p>{where ? `Connected to ${where}.` : "Connected."}</p>
      <p className={error ? "error" : "muted"}>
        {error ?? "It works."} Last checked {formatTime(checked_at)}.
      </p>
    </>
  );
}

function Removal(props: {
  service: Service;
  busy: boolean;
  onRemove: () => void;
  onKeep: () => void;
}) {
  const open = useOpenPosts(props.service);
  const name = SERVICE_NAMES[props.service];
  return (
    <>
      <p role="alert">
        Piggy forgets the key, and you cannot publish through {name} until you connect it again.{" "}
        {open > 0 && (
          <strong>
            {open === 1 ? "1 post is" : `${open} posts are`} still on the way there. {name}{" "}
            publishes what it has, but Piggy can neither take it back nor tell you what became of
            it.
          </strong>
        )}
      </p>
      <div className="actions">
        <button type="button" className="button secondary" onClick={props.onRemove}>
          Remove {name}
        </button>
        <button type="button" className="button" disabled={props.busy} onClick={props.onKeep}>
          Keep it
        </button>
      </div>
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
