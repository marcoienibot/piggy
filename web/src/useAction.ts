import { useState } from "react";

/** Runs one action at a time and keeps the message of the one that failed. */
export function useAction() {
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function run(action: () => Promise<unknown>) {
    if (busy) {
      return;
    }
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (error) {
      setError(error instanceof Error ? error.message : String(error));
    }
    setBusy(false);
  }

  return { busy, error, run, clearError: () => setError("") };
}
