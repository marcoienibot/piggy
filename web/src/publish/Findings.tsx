import { listed } from "../channels/useChannels";
import type { Finding } from "./check";

/** What stands in the way, and what the user should know. Every line leads to its place. */
export function Findings(props: { findings: Finding[]; onGoTo: (finding: Finding) => void }) {
  if (props.findings.length === 0) {
    return null;
  }
  return (
    <ul className="findings">
      {props.findings.map((finding) => {
        const { problem, targets, tab } = finding;
        const { severity, message, segment, media, setting } = problem;
        const names = listed(targets.map(({ channel }) => channel.label));
        // What the channel is like cannot be changed here.
        const hasPlace = segment !== undefined || setting !== undefined;
        const className = severity === "error" ? "finding severe" : "finding";
        const text = (
          <>
            <strong>{names}:</strong> {message}
          </>
        );
        return (
          <li key={`${tab} ${message} ${segment} ${media} ${setting}`}>
            {hasPlace ? (
              <button type="button" className={className} onClick={() => props.onGoTo(finding)}>
                {text}
              </button>
            ) : (
              <p className={className}>{text}</p>
            )}
          </li>
        );
      })}
    </ul>
  );
}
