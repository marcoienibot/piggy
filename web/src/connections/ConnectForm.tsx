import { type SubmitEvent, useId } from "react";
import type { Service } from "../sync/db";
import { useAction } from "../useAction";
import { type Connection, connect } from "./api";

/** The server tries the key first. If it does not work, whatever was there before stays. */
export function ConnectForm(props: {
  service: Service;
  url: string;
  onConnected: (connection: Connection) => void;
  onCancel?: () => void;
}) {
  const { service } = props;
  const { busy, error, run } = useAction();
  const [urlId, keyId] = [useId(), useId()];

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const api_key = String(form.get("api_key")).trim();
    const url = String(form.get("url")).trim();
    run(async () =>
      props.onConnected(
        await connect(service, service === "postiz" ? { url, api_key } : { api_key }),
      ),
    );
  }

  return (
    <form onSubmit={submit} aria-busy={busy}>
      {service === "postiz" && (
        <div className="field">
          <label htmlFor={urlId}>Address of Postiz</label>
          <input
            id={urlId}
            name="url"
            // The server completes an address without "https://", and a field for URLs refuses that.
            type="text"
            inputMode="url"
            required
            defaultValue={props.url}
            placeholder="https://postiz.example.com"
            autoCapitalize="none"
            autoCorrect="off"
          />
        </div>
      )}
      <div className="field">
        <label htmlFor={keyId}>API key</label>
        <input
          id={keyId}
          name="api_key"
          type="password"
          required
          // It is not the password of this site, so no password manager should fill it in or keep it.
          autoComplete="off"
          data-1p-ignore
          data-lpignore="true"
        />
        <p className="muted">It stays on your server, and nobody can read it there again.</p>
      </div>
      <p role="alert" className="error">
        {error}
      </p>
      <div className="actions">
        <button type="submit" className="button">
          {busy ? "Trying it…" : "Connect"}
        </button>
        {props.onCancel && (
          <button
            type="button"
            className="button secondary"
            disabled={busy}
            onClick={props.onCancel}
          >
            Cancel
          </button>
        )}
      </div>
    </form>
  );
}
