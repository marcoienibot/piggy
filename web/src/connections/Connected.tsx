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
  /** Gets the focus when a button goes away that had it. */
  heading: RefObject<HTMLElement | null>;
  /** What happens when it is removed. */
  removal: ReactNode;
  /** To enter another login. Missing if this version of the app does not know how. */
  form?: (close: () => void) => ReactNode;
  onRefresh: () => Promise<void>;
  onRemove: () => Promise<void>;
}) {
  const { name, secret, where, checkedAt, problem, heading, removal, form } = props;
  const [mode, setMode] = useState<"show" | "replace" | "remove">("show");
  const { busy, error, run } = useAction();

  function show(next: typeof mode) {
    setMode(next);
    heading.current?.focus();
  }

  return (
    <div className="connected" aria-busy={busy}>
      <p>{where ? `Connected to ${where}.` : "Connected."}</p>
      <p className={problem ? "error" : "muted"}>
        {problem ?? "It works."} Last checked {formatTime(checkedAt)}.
      </p>
      <p role="alert" className="error">
        {error}
      </p>
      {mode === "replace" && form?.(() => show("show"))}
      {mode === "remove" && (
        <>
          <p role="alert">{removal}</p>
          <div className="actions">
            <button type="button" className="button secondary" onClick={() => run(props.onRemove)}>
              Remove {name}
            </button>
            <button type="button" className="button" disabled={busy} onClick={() => show("show")}>
              Keep it
            </button>
          </div>
        </>
      )}
      {mode === "show" && (
        <div className="actions">
          <button type="button" className="button secondary" onClick={() => run(props.onRefresh)}>
            {busy ? "Asking…" : "Test and refresh"}
          </button>
          {form && (
            <button
              type="button"
              className="button secondary"
              disabled={busy}
              onClick={() => show("replace")}
            >
              Replace the {secret}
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
