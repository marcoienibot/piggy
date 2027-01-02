import { useState } from "react";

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
  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      setState("Copied");
    } catch {
      // The text can still be selected.
      setState("Not copied");
    }
  }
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
        onClick={copy}
      >
        <span role="status">{state}</span>
      </button>
    </div>
  );
}
