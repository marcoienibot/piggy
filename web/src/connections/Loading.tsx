/** What a panel shows until its content is there. */
export function Loading({ error, onRetry }: { error: string; onRetry: () => void }) {
  return error ? (
    <>
      <p role="alert" className="error">
        {error}
      </p>
      <button type="button" className="button secondary" onClick={onRetry}>
        Try again
      </button>
    </>
  ) : (
    <p className="muted">Loading…</p>
  );
}
