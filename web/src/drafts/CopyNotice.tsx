/**
 * The version that lost when two devices, or a device and an AI agent, changed the same words. A post that is
 * out cannot use it any more.
 */
export function CopyNotice(props: { text: string; onUse?: () => void; onDiscard?: () => void }) {
  return (
    <aside className="copy-notice" aria-label="Other version">
      <p>
        <strong>This text was changed in two places.</strong> The other version is:
      </p>
      <blockquote dir="auto">{props.text || "(empty)"}</blockquote>
      {props.onUse && (
        <div className="actions">
          <button type="button" className="button secondary" onClick={props.onUse}>
            Use this version
          </button>
          <button type="button" className="button secondary" onClick={props.onDiscard}>
            Discard
          </button>
        </div>
      )}
    </aside>
  );
}
