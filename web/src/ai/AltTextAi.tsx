import { useRef, useState } from "react";
import { Icon } from "../Icon";
import { ICONS } from "../icons";
import { isByAi, type Media } from "../sync/db";
import { useAi } from "./AiProvider";
import { writeAltText } from "./server";
import "./ai.css";

/**
 * What the AI did about an alt text, and a button to let it write one. The server must know the same alt
 * text for that, so `isSynced` says whether it does.
 */
export function AltTextAi(props: {
  id: string;
  media: Media;
  /** Of the row of the image. */
  version: number;
  isSynced: boolean;
}) {
  const { id, media, version, isSynced } = props;
  const { offline, isReady } = useAi();
  const [isAsking, setIsAsking] = useState(false);
  const [failure, setFailure] = useState({ error: "", version });
  const section = useRef<HTMLElement>(null);
  // An error is over when the image changed since the request, also if it comes later than the change.
  const error = failure.version === version && failure.error;
  const isPending = media.alt_source === "pending";
  const canWrite = !media.alt_text || isByAi(media);

  async function write() {
    // The button goes away.
    section.current?.focus();
    setIsAsking(true);
    setFailure({ error: "", version });
    try {
      await writeAltText(id);
    } catch (error) {
      setFailure({ error: error instanceof Error ? error.message : String(error), version });
    }
    setIsAsking(false);
  }

  const messages = [error || media.alt_problem];
  if (isPending) {
    messages[0] = "The AI is writing an alt text…";
  }
  if (isByAi(media)) {
    messages.push("Written by AI. Check that it is right.");
  }
  return (
    <section ref={section} className="ai-alt-text" aria-label="AI alt text" tabIndex={-1}>
      <p role="status" className="muted">
        {messages.filter(Boolean).join(" ")}
      </p>
      {canWrite && !isPending && isReady && isSynced && !offline && (
        <button
          type="button"
          className="button secondary quiet"
          disabled={isAsking}
          onClick={write}
        >
          <Icon path={ICONS.ai} />
          {media.alt_text ? "Write again" : "Write with AI"}
        </button>
      )}
    </section>
  );
}
