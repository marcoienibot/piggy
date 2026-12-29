import { Link } from "react-router";
import { useAi } from "./AiProvider";

/** Says why the AI buttons are missing, unless the owner has no AI at all. */
export function AiNotice() {
  const { offline, status, isReady } = useAi();
  if (offline && (isReady || !status)) {
    return (
      <p className="muted">
        You are offline. The AI needs the server, so its buttons come back with the connection.
      </p>
    );
  }
  if (!isReady && status?.providers.some(({ is_installed }) => is_installed)) {
    return (
      <p className="muted">
        The AI cannot be used now. <Link to="/settings">The settings</Link> say why.
      </p>
    );
  }
  return null;
}
