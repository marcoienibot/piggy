import { useState } from "react";
import { db, type Failure } from "./sync/db";
import { useSyncState } from "./sync/useSync";

/** Tells whether the user's work has reached the server, and what became of the work that cannot. */
export function SyncStatus({ offline }: { offline: boolean }) {
  const state = useSyncState();
  if (!state) {
    return null;
  }
  const { waiting, trouble, failures } = state;

  let kind = "saved";
  let text = "Saved on the server";
  if (waiting > 0) {
    kind = offline || trouble ? "waiting" : "saving";
    const changes = waiting === 1 ? "1 change is" : `${waiting} changes are`;
    text = "Saving…";
    if (offline) {
      text = `Offline: ${changes} kept in this browser until Piggy can be reached.`;
    } else if (trouble) {
      text = `${changes} kept in this browser. ${trouble}`;
    }
  } else if (offline) {
    kind = "waiting";
    text = "Offline: everything you wrote so far is on the server.";
  }

  return (
    <>
      <p className={`sync-status ${kind}`}>{text}</p>
      {/* Only what the user should know at once. "Saving…" would be read out on every keystroke. */}
      <p role="status" className="visually-hidden">
        {offline
          ? "Offline. Changes are kept in this browser until Piggy can be reached."
          : waiting > 0 && trouble}
      </p>
      <div role="status" className="failures">
        {failures.map((failure) => (
          <FailurePanel key={failure.id} failure={failure} />
        ))}
      </div>
    </>
  );
}

function FailurePanel({ failure }: { failure: Failure }) {
  const [copied, setCopied] = useState(false);
  const { what, text } = describe(failure.change);

  async function copy() {
    await navigator.clipboard.writeText(text);
    setCopied(true);
  }

  return (
    <section className="panel failure">
      <h2>{what}</h2>
      <p>{failure.error}</p>
      {text && <blockquote>{text}</blockquote>}
      <div className="actions">
        {text && (
          <button type="button" className="button secondary" onClick={copy}>
            {copied ? "Copied" : "Copy text"}
          </button>
        )}
        <button
          type="button"
          className="button secondary"
          onClick={() => db.failures.delete(failure.id)}
        >
          Dismiss
        </button>
      </div>
    </section>
  );
}

function describe(change: Failure["change"]): { what: string; text: string } {
  switch (change.type) {
    case "upload":
      return { what: `“${change.name}” was not uploaded`, text: "" };
    case "delete_post":
      return { what: "A draft was not deleted", text: "" };
    case "save_alt_text":
      return { what: "An alt text was not saved", text: change.text };
    case "save_post":
      return {
        what: "A draft was not saved completely",
        text: change.segments.map(({ text }) => text).join("\n\n"),
      };
  }
}
