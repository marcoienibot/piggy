import { useLiveQuery } from "dexie-react-hooks";
import { type ReactNode, type RefObject, useState } from "react";
import { formatTime } from "../publish/time";
import { useAction } from "../useAction";

/** Whether a login works, and what the user can do about it: test it, replace it, remove it. */
export function Connected(props: {
  name: string;
  /** Such as "key". */
  secret: string;
  /** Such as "Acme" or an address. */
  where: string;
  checkedAt: number;
  /** What is wrong. */
  problem: string | null;
  /** What to do next, if there is something, with the buttons that are here. */
  hint?: string | false;
  /** Gets the focus when a button goes away that had it. */
  heading: RefObject<HTMLElement | null>;
  /** The posts that removing it has consequences for. */
  countPosts: () => Promise<number>;
  /** What happens when it is removed. */
  removal: (posts: number) => ReactNode;
  /** To enter another login. Missing if this version of the app does not know how. */
  form?: (close: () => void) => ReactNode;
  onRefresh: () => Promise<void>;
  onRemove: () => Promise<void>;
}) {
  const { name, secret, where, checkedAt, problem, heading, form } = props;
  const [mode, setMode] = useState<"show" | "replace" | "remove">("show");
  const { busy, error, run, clearError } = useAction();

  function show(next: typeof mode) {
    clearError();
    setMode(next);
    heading.current?.focus();
  }

  return (
    <div className="connected" aria-busy={busy}>
      <p>{where ? `Connected to ${where}.` : "Connected."}</p>
      <p role="status" className={problem ? "error" : "muted"}>
        {problem ?? "It works."} Last checked {formatTime(checkedAt)}.
      </p>
      <p role="alert" className="error">
        {error}
      </p>
      {mode === "replace" && form?.(() => show("show"))}
      {mode === "remove" && (
        <Removal
          {...{ name, busy }}
          countPosts={props.countPosts}
          warning={props.removal}
          onRemove={() => run(props.onRemove)}
          onKeep={() => show("show")}
        />
      )}
      {mode === "show" && !error && props.hint && <p>{props.hint}</p>}
      {mode === "show" && (
        <div className="actions">
          <button type="button" className="button secondary" onClick={() => run(props.onRefresh)}>
            {busy ? "Asking…" : "Refresh"}
          </button>
          {form && (
            <button
              type="button"
              className="button secondary"
              disabled={busy}
              onClick={() => show("replace")}
            >
              Replace {secret}
            </button>
          )}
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
    </div>
  );
}

/** Asks whether the user really wants to remove something, and says what happens then. */
export function Removal(props: {
  name: string;
  busy: boolean;
  countPosts: () => Promise<number>;
  warning: (posts: number) => ReactNode;
  onRemove: () => void;
  onKeep: () => void;
}) {
  const { name, busy, countPosts, warning, onRemove, onKeep } = props;
  const posts = useLiveQuery(countPosts);
  const isKnown = posts !== undefined;
  return (
    <>
      <p role="alert">{isKnown && warning(posts)}</p>
      <div className="actions">
        <button type="button" className="button secondary" disabled={!isKnown} onClick={onRemove}>
          Remove {name}
        </button>
        <button type="button" className="button" disabled={busy} onClick={onKeep}>
          Keep it
        </button>
      </div>
    </>
  );
}
