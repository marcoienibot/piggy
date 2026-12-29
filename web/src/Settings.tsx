import { useLiveQuery } from "dexie-react-hooks";
import { useEffect, useState } from "react";
import { signOut, Unreachable } from "./api";
import { PageHeading } from "./PageHeading";
import { db, wipe } from "./sync/db";

export function Settings(props: { stopSync: () => void; onSignedOut: () => void }) {
  return (
    <>
      <PageHeading title="Settings" />
      <section className="panel">
        <h2>This browser</h2>
        <p>
          Your drafts are also stored in this browser, so that you can write without a connection.
        </p>
        <StorageNote />
      </section>
      <Session {...props} />
    </>
  );
}

function StorageNote() {
  const [isKept, setIsKept] = useState<boolean>();
  useEffect(() => {
    navigator.storage?.persisted?.().then(setIsKept, console.error);
  }, []);
  if (isKept === undefined) {
    return null;
  }
  return (
    <p className="muted">
      {isKept
        ? "The browser keeps them until you sign out."
        : "The browser may delete them when your device runs out of space. What is saved on the server is safe. Installing Piggy as an app usually prevents this."}
    </p>
  );
}

function Session({ stopSync, onSignedOut }: { stopSync: () => void; onSignedOut: () => void }) {
  const waiting = useLiveQuery(() => db.outbox.count());
  const [asking, setAsking] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function submit() {
    if (busy) {
      return;
    }
    if (!asking && (await db.outbox.count()) > 0) {
      setAsking(true);
      return;
    }
    setBusy(true);
    setError("");
    try {
      await signOut();
    } catch (error) {
      setBusy(false);
      setError(
        error instanceof Unreachable
          ? "You are still signed in: signing out needs the server, and Piggy cannot be reached. Try again when you are back online."
          : String(error instanceof Error ? error.message : error),
      );
      return;
    }
    // An answer that arrives late must not bring back what is deleted here.
    stopSync();
    try {
      await wipe(db);
      onSignedOut();
    } catch (error) {
      setBusy(false);
      setError(
        `You are signed out, but this browser did not delete your drafts. Delete the data of this site in the browser's settings. (${error})`,
      );
    }
  }

  const isWarning = asking && Boolean(waiting);
  let label = isWarning ? "Sign out and delete them" : "Sign out";
  if (busy) {
    label = "Signing out…";
  }
  return (
    <section className="panel">
      <h2>Session</h2>
      <p>You are signed in on this browser. Signing out deletes your drafts from it.</p>
      <div role="alert" className="error">
        {isWarning && (
          <p>
            {waiting === 1 ? "1 change has" : `${waiting} changes have`} not reached the server yet.
            If you sign out now, you lose {waiting === 1 ? "it" : "them"} for good.
          </p>
        )}
        {error && <p>{error}</p>}
      </div>
      <div className="actions">
        <button type="button" className="button secondary" onClick={submit}>
          {label}
        </button>
        {isWarning && !busy && (
          <button type="button" className="button" onClick={() => setAsking(false)}>
            Stay signed in
          </button>
        )}
      </div>
    </section>
  );
}
