import type { RefObject } from "react";

/** What a panel shows until its content is there. */
export function Loading(props: {
  error: string;
  /** Gets the focus when the button goes away. */
  heading: RefObject<HTMLElement | null>;
  onRetry: () => void;
}) {
  const { error, heading, onRetry } = props;

  function retry() {
    heading.current?.focus();
    onRetry();
  }

  return error ? (
    <>
      <p role="alert" className="error">
        {error}
      </p>
      <button type="button" className="button secondary" onClick={retry}>
        Try again
      </button>
    </>
  ) : (
    <p className="muted">Loading…</p>
  );
}
