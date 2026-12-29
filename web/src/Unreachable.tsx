import { useState } from "react";
import { Card } from "./Card";

export function Unreachable({ onRetry }: { onRetry: () => Promise<void> }) {
  const [status, setStatus] = useState("");

  async function retry() {
    setStatus("Trying again…");
    await onRetry();
    setStatus("Still no answer.");
  }

  return (
    <Card title="Cannot reach Piggy">
      <p>The server did not answer. Check your connection, and that Piggy is running.</p>
      <button type="button" className="button" onClick={retry}>
        Try again
      </button>
      <p role="status" className="muted">
        {status}
      </p>
    </Card>
  );
}
