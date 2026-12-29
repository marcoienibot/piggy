import { useState } from "react";
import { signOut, Unreachable } from "./api";
import { PageHeading } from "./PageHeading";

export function Settings({ onSignedOut }: { onSignedOut: () => void }) {
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function submit() {
    if (busy) {
      return;
    }
    setBusy(true);
    setError("");
    try {
      await signOut();
      onSignedOut();
    } catch (error) {
      setBusy(false);
      setError(
        error instanceof Unreachable
          ? "You are still signed in: signing out needs the server, and Piggy cannot be reached. Try again when you are back online."
          : String(error instanceof Error ? error.message : error),
      );
    }
  }

  return (
    <>
      <PageHeading title="Settings" />
      <section className="panel">
        <h2>Session</h2>
        <p>You are signed in on this browser.</p>
        <button type="button" className="button secondary" onClick={submit}>
          {busy ? "Signing out…" : "Sign out"}
        </button>
        <p role="alert" className="error">
          {error}
        </p>
      </section>
    </>
  );
}
