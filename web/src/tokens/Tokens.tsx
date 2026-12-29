import { type SubmitEvent, useCallback, useEffect, useId, useRef, useState } from "react";
import { formatTime } from "../publish/time";
import { useAction } from "../useAction";
import { createToken, getTokens, revokeToken, type Token } from "./api";
import { Copyable, Instructions } from "./Instructions";

/** The agents that can write drafts here. */
export function Tokens() {
  const [tokens, setTokens] = useState<Token[]>();
  /** Only until the user closes it. */
  const [secret, setSecret] = useState<string>();
  const { busy, error, run } = useAction();
  const heading = useRef<HTMLHeadingElement>(null);
  const nameId = useId();

  // biome-ignore lint/correctness/useExhaustiveDependencies: `run` only keeps a second one from starting
  const load = useCallback(() => run(async () => setTokens(await getTokens())), []);
  useEffect(() => {
    load();
  }, [load]);

  function create(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = event.currentTarget;
    const name = String(new FormData(form).get("name")).trim();
    run(async () => {
      const { secret, ...token } = await createToken(name);
      form.reset();
      setTokens((tokens = []) => [...tokens, token]);
      setSecret(secret);
      heading.current?.focus();
    });
  }

  function revoke({ id }: Token) {
    run(async () => {
      await revokeToken(id);
      setTokens((tokens = []) => tokens.filter((token) => token.id !== id));
      heading.current?.focus();
    });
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
          <Copyable label="Token" text={secret} />
          <Instructions token={secret} />
          <button type="button" className="button secondary" onClick={() => setSecret(undefined)}>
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
      {!tokens && !busy && (
        <button type="button" className="button secondary" onClick={load}>
          Try again
        </button>
      )}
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
                Create a token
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
  const { name, created_at, last_used_at } = token;
  return (
    <li>
      <p>
        <strong>{name}</strong>
        <br />
        <span className="muted">
          Created {formatTime(created_at)}.{" "}
          {last_used_at ? `Last used ${formatTime(last_used_at)}.` : "Never used."}
        </span>
      </p>
      {isAsking ? (
        <div className="actions">
          <button type="button" className="button secondary" disabled={busy} onClick={onRevoke}>
            Revoke {name}
          </button>
          <button
            type="button"
            className="button"
            disabled={busy}
            onClick={() => setIsAsking(false)}
          >
            Keep it
          </button>
        </div>
      ) : (
        <button
          type="button"
          className="button secondary"
          aria-label={`Revoke ${name}`}
          onClick={() => setIsAsking(true)}
        >
          Revoke
        </button>
      )}
    </li>
  );
}
