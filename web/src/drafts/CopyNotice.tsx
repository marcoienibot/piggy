/** The version that lost when two devices changed the same words. */
export function CopyNotice(props: { text: string; onUse: () => void; onDiscard: () => void }) {
  return (
    <aside className="copy-notice" aria-label="Other version">
      <p>
        <strong>This text was changed on two devices.</strong> The other version is:
      </p>
      <blockquote>{props.text || "(empty)"}</blockquote>
      <div className="actions">
        <button type="button" className="button secondary" onClick={props.onUse}>
          Use this version
        </button>
        <button type="button" className="button secondary" onClick={props.onDiscard}>
          Discard
        </button>
      </div>
    </aside>
  );
}
