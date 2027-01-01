import { type SubmitEvent, useId, useRef, useState } from "react";
import { Copyable } from "../Copyable";
import { Loading } from "../connections/Loading";
import { formatTime } from "../publish/time";
import { useAction } from "../useAction";
import { useLoaded } from "../useLoaded";
import { createToken, getTokens, revokeToken, type Token } from "./api";
import { Instructions } from "./Instructions";

/** The agents that can write drafts here. */
export function Tokens() {
  const { value: tokens, error: problem, load, change } = useLoaded(getTokens, "");
  /** Only until the user closes it. */
  const [secret, setSecret] = useState<string>();
  const { busy, error, run } = useAction();
  const heading = useRef<HTMLHeadingElement>(null);
  const nameId = useId();

  function create(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = event.currentTarget;
    const name = String(new FormData(form).get("name")).trim();
    run(async () => {
      const { secret, ...token } = await createToken(name);
      form.reset();
      change((tokens) => [...tokens, token]);
      setSecret(secret);
      heading.current?.focus();
    });
  }

  function revoke({ id }: Token) {
    run(async () => {
      await revokeToken(id);
      change((tokens) => tokens.filter((token) => token.id !== id));
      heading.current?.focus();
    });
  }

  /** The button goes away, and the focus must not get lost with it. */
  function close() {
    setSecret(undefined);
    heading.current?.focus();
  }

  return (
    <section className="panel" aria-label="AI agents" aria-busy={busy}>
      <h2 ref={heading} tabIndex={-1}>
        AI agents
      </h2>
      <p>
        Agents such as Claude Code or Codex can write drafts for you. They can read all your posts
        and change your drafts, but they cannot publish anything: you read the draft, change it, and
        publish it here.
      </p>
      {secret && (
        <div className="new-token">
          <p role="status">
            <strong>This is the only time that Piggy shows this token.</strong> Whoever has it can
            read your posts and change your drafts.
          </p>
          <Copyable isCode label="Token" text={secret} />
          <Instructions token={secret} />
          <button type="button" className="button secondary" onClick={close}>
            Done
          </button>
        </div>
      )}
      {tokens && tokens.length > 0 && (
        <ul className="tokens">
          {tokens.map((token) => (
            <TokenItem key={token.id} token={token} busy={busy} onRevoke={() => revoke(token)} />
          ))}
        </ul>
      )}
      <p role="alert" className="error">
        {error}
      </p>
      {(!tokens || problem) && <Loading error={problem} heading={heading} onRetry={load} />}
      {tokens && !secret && (
        <>
          <form onSubmit={create}>
            <div className="field">
              <label htmlFor={nameId}>Name of the agent</label>
              <input id={nameId} name="name" required maxLength={50} placeholder="Claude Code" />
              <p className="muted">Drafts show this name.</p>
            </div>
            <div className="actions">
              <button type="submit" className="button">
                Create token
              </button>
            </div>
          </form>
          <details>
            <summary>How to connect an agent</summary>
            <Instructions />
          </details>
        </>
      )}
    </section>
  );
}

function TokenItem(props: { token: Token; busy: boolean; onRevoke: () => void }) {
  const { token, busy, onRevoke } = props;
  const [isAsking, setIsAsking] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const { name, created_at, last_used_at } = token;

  /** The button that was used goes away here too. */
  function ask(isAsking: boolean) {
    setIsAsking(isAsking);
    heading.current?.focus();
  }

  return (
    <li>
      <div>
        <h3 ref={heading} tabIndex={-1}>
          {name}
        </h3>
        <p className="muted">
          Created {formatTime(created_at)}.{" "}
          {last_used_at ? `Last used ${formatTime(last_used_at)}.` : "Never used."}
        </p>
      </div>
      {isAsking ? (
        <div className="actions">
          <button type="button" className="button secondary" disabled={busy} onClick={onRevoke}>
            Revoke {name}
          </button>
          <button type="button" className="button" disabled={busy} onClick={() => ask(false)}>
            Keep it
          </button>
        </div>
      ) : (
        <button
          type="button"
          className="button secondary"
          aria-label={`Revoke ${name}`}
          onClick={() => ask(true)}
        >
          Revoke
        </button>
      )}
    </li>
  );
}
