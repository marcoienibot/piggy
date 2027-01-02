import { useState } from "react";
import { changes } from "./changes";
import { focusOnHeading } from "./publish/focus";
import { db, type Failure } from "./sync/db";
import { inOrder } from "./sync/mutations";
import { asTyped } from "./sync/segments";
import { forgetLost, useLost, useUnsaved } from "./sync/unsaved";
import { useSyncState } from "./sync/useSync";

/** Tells whether the user's work has reached the server, and what became of the work that cannot. */
export function SyncStatus({ offline }: { offline: boolean }) {
  const state = useSyncState();
  const unsaved = useUnsaved();
  const lost = useLost();
  if (!state) {
    // Holds the place, so that the page does not jump under a finger when the text appears.
    return <p className="sync-status saving">&nbsp;</p>;
  }
  const { waiting, trouble, failures } = state;
  const failed = failures.length + lost.length;

  let kind = "saved";
  let text = "Saved on the server";
  if (unsaved) {
    kind = "failed";
    text = `Your last change is not saved, because this browser could not store it. Copy your text before you leave this page. (${unsaved})`;
  } else if (waiting > 0 && lost.length === 0) {
    kind = offline || trouble ? "waiting" : "saving";
    const kept = `${changes(waiting, "is", "are")} kept in this browser`;
    text = "Saving…";
    if (offline) {
      text = `Offline: ${kept} until Piggy can be reached.`;
    } else if (trouble) {
      text = `${kept}. ${trouble}`;
    }
  } else if (failed > 0) {
    kind = "failed";
    text = `${changes(failed, "was", "were")} not saved. The top of this page says why.`;
  } else if (offline) {
    kind = "waiting";
    text = "Offline: everything you wrote so far is on the server.";
  }

  return (
    <>
      <p className={`sync-status ${kind}`} role={unsaved && "alert"}>
        {text}
      </p>
      {/* Only what the user should know at once. "Saving…" would be read out on every keystroke. */}
      <p role="status" className="visually-hidden">
        {offline
          ? "Offline. Changes are kept in this browser until Piggy can be reached."
          : waiting > 0 && trouble}
      </p>
      <div role="status" className="failures">
        {lost.length > 0 && (
          <section className="panel failure">
            <h2>{changes(lost.length, "was", "were")} not saved</h2>
            <p>
              This browser could not store everything. Look at what you changed before you publish
              it. ({lost[0]?.[1]})
            </p>
            <div className="actions">
              {/* In order, so that a tap on "Publish" from before still finds that something is lost. */}
              <Dismiss onClick={() => inOrder(async () => forgetLost(lost))} />
            </div>
          </section>
        )}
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
      {text && <blockquote dir="auto">{text}</blockquote>}
      <div className="actions">
        {text && (
          <button type="button" className="button secondary" onClick={copy}>
            {copied ? "Copied" : "Copy text"}
          </button>
        )}
        <Dismiss onClick={() => db.failures.delete(failure.id)} />
      </div>
    </section>
  );
}

function Dismiss({ onClick }: { onClick: () => void }) {
  return (
    <button
      type="button"
      className="button secondary"
      onClick={() => {
        onClick();
        focusOnHeading();
      }}
    >
      Dismiss
    </button>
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
    case "save_ai_action":
    case "reset_ai_action":
      return { what: "An AI button was not saved", text: "" };
    case "save_ai_settings":
      return { what: "The AI settings were not saved", text: "" };
    case "save_posting_times":
      return { what: "Your posting times were not saved", text: "" };
    case "save_person": {
      const { name, texts = {} } = change;
      const lines = [name, ...Object.values(texts)].filter(Boolean);
      return { what: "Somebody in the address book was not saved", text: lines.join("\n") };
    }
    case "delete_person":
      return { what: "Somebody was not removed from the address book", text: "" };
    case "save_group":
      return { what: "A group of accounts was not saved", text: "" };
    case "delete_group":
      return { what: "A group of accounts was not removed", text: "" };
    case "save_post":
      return { what: "A draft was not saved completely", text: textOf(change.segments) };
    case "save_channels":
      return { what: "The channels of a draft were not saved", text: "" };
    case "save_variant":
      return {
        what: "The text for one channel was not saved completely",
        text: textOf(change.segments ?? []),
      };
    case "save_settings":
      return { what: "The settings for one channel were not saved", text: "" };
    case "publish": {
      const [first] = change.deliveries;
      return {
        what: "A post was not published as you asked",
        text: first ? textOf(asTyped({ ...first, content: first })) : "",
      };
    }
    case "unschedule":
      return { what: "A post was not taken back", text: "" };
    case "reschedule":
      return { what: "The time of a post was not changed", text: "" };
    case "resolve_delivery":
      return { what: "What you said about a post was not saved", text: "" };
    case "restore_delivery":
      return {
        what: "The server does not know any more that this was published",
        text: textOf(change.delivery.content.segments),
      };
    default:
      // Another version of the app can have left it here.
      change satisfies never;
      return { what: "A change was not saved", text: "" };
  }
}

function textOf(segments: { text: string }[]) {
  return segments.map(({ text }) => text).join("\n\n");
}
