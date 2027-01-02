import { useState } from "react";

/** Returns whether it worked. Without HTTPS, a browser has no clipboard. The text can still be selected then. */
export async function copy(text: string) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

/** A text with a button that copies it. */
export function Copyable(props: {
  /** What it is, for screen readers. */
  label: string;
  text: string;
  /** For a terminal or a file, and not for people. */
  isCode?: boolean;
}) {
  const { label, text, isCode = false } = props;
  const [state, setState] = useState("Copy");
  return (
    <div className="copyable">
      {isCode ? (
        <pre>
          <code>{text}</code>
        </pre>
      ) : (
        <p dir="auto">{text}</p>
      )}
      <button
        type="button"
        className="button secondary"
        aria-label={`Copy: ${label}`}
        onClick={async () => setState((await copy(text)) ? "Copied" : "Not copied")}
      >
        <span role="status">{state}</span>
      </button>
    </div>
  );
}
