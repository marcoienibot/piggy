import { useLiveQuery } from "dexie-react-hooks";
import { createContext, type ReactNode, type SubmitEvent, use, useId, useState } from "react";
import { Refused, setUp, signIn } from "./api";
import { Card } from "./Card";
import { changes } from "./changes";
import { useIsShared } from "./share/SharePage";
import { db } from "./sync/db";

const MIN_PASSWORD_LENGTH = 12;

export function SetUp(props: { onSignedIn: () => void; onAlreadySetUp: () => void }) {
  async function submit(form: FormData) {
    try {
      await setUp(String(form.get("code")).trim(), String(form.get("password")));
    } catch (error) {
      if (error instanceof Refused && error.status === 409) {
        props.onAlreadySetUp();
      }
      throw error;
    }
    props.onSignedIn();
  }

  const codeId = useId();
  return (
    <Card title="Set up Piggy">
      <p>
        Piggy printed a one-time setup code when it started. Look for it in the terminal or in the
        service log.
      </p>
      <Form action={submit} submitLabel="Set up">
        <div className="field">
          <label htmlFor={codeId}>Setup code</label>
          <input
            id={codeId}
            name="code"
            className="code"
            required
            autoComplete="off"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            // biome-ignore lint/a11y/noAutofocus: filling in this form is the only thing to do here
            autoFocus
          />
        </div>
        <NewPasswordField label="Choose a password" />
      </Form>
    </Card>
  );
}

export function SignIn({ onSignedIn, problem }: { onSignedIn: () => void; problem: string }) {
  async function submit(form: FormData) {
    await signIn(String(form.get("password")));
    onSignedIn();
  }

  // Signing in has to work even if the storage of the browser does not.
  const waiting = useLiveQuery(() => db.outbox.count().catch(() => 0)) ?? 0;
  const isShared = useIsShared();
  return (
    <Card title="Sign in">
      {problem && (
        <p role="alert" className="error">
          {problem}
        </p>
      )}
      {waiting > 0 && (
        <p>
          {changes(waiting, "is", "are")} still waiting in this browser. Sign in to send everything
          to the server.
        </p>
      )}
      {isShared && <p>Sign in to get a draft with what was shared.</p>}
      <Form action={submit} submitLabel="Sign in">
        <PasswordField label="Password" autoComplete="current-password" autoFocus />
      </Form>
    </Card>
  );
}

/** Whether the form that a field is in waits for the server. */
const Busy = createContext(false);

export function Form(props: {
  action: (form: FormData) => Promise<void>;
  submitLabel: string;
  onCancel?: () => void;
  children: ReactNode;
}) {
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) {
      return;
    }
    setBusy(true);
    setError("");
    try {
      await props.action(new FormData(event.currentTarget));
    } catch (error) {
      setError(error instanceof Error ? error.message : String(error));
    }
    setBusy(false);
  }

  return (
    <form onSubmit={submit} aria-busy={busy}>
      {/* Password managers file the password under this name. */}
      <input type="text" name="username" value="owner" autoComplete="username" readOnly hidden />
      <Busy value={busy}>{props.children}</Busy>
      <p role="alert" className="error">
        {error}
      </p>
      <div className="actions">
        <button type="submit" className="button">
          {busy ? "One moment…" : props.submitLabel}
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

export function NewPasswordField({ label }: { label: string }) {
  return (
    <PasswordField
      label={label}
      hint={`At least ${MIN_PASSWORD_LENGTH} characters.`}
      minLength={MIN_PASSWORD_LENGTH}
      autoComplete="new-password"
    />
  );
}

export function PasswordField(props: {
  label: string;
  name?: string;
  hint?: string;
  minLength?: number;
  autoComplete: "new-password" | "current-password";
  autoFocus?: boolean;
}) {
  const [visible, setVisible] = useState(false);
  const id = useId();
  const hintId = useId();
  return (
    <div className="field">
      <label htmlFor={id}>{props.label}</label>
      <div className="password">
        <input
          id={id}
          name={props.name ?? "password"}
          // Unlike a disabled one, it keeps the focus.
          readOnly={use(Busy)}
          type={visible ? "text" : "password"}
          required
          minLength={props.minLength}
          autoComplete={props.autoComplete}
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          aria-describedby={props.hint && hintId}
          // biome-ignore lint/a11y/noAutofocus: only the sign-in page, where it is the only field
          autoFocus={props.autoFocus}
        />
        <button
          type="button"
          aria-label={visible ? "Hide password" : "Show password"}
          onClick={() => setVisible(!visible)}
        >
          {visible ? "Hide" : "Show"}
        </button>
      </div>
      {props.hint && (
        <p id={hintId} className="muted">
          {props.hint}
        </p>
      )}
    </div>
  );
}
