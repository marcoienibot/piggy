import {
  type ChangeEvent,
  Fragment,
  type ReactNode,
  type SubmitEvent,
  useId,
  useState,
} from "react";
import { useAction } from "../useAction";

export interface Field {
  /** As the server calls it. */
  name: string;
  label: string;
  kind: "address" | "secret";
  placeholder?: string;
}

export type Values = Record<string, string>;

/** What it takes to use a service or an account. */
export interface Login {
  fields: Field[];
  /** How the user gets the secret. `values` is what they have entered so far. */
  Steps: (props: { values: Values }) => ReactNode;
}

/** The server tries the login first. If it does not work, whatever was there before stays. */
export function LoginForm(props: {
  login: Login;
  /** What does not have to be entered again. */
  known?: Values;
  onSubmit: (values: Values) => Promise<void>;
  onCancel: () => void;
}) {
  const { fields, Steps } = props.login;
  const [values, setValues] = useState<Values>(props.known ?? {});
  const { busy, error, run } = useAction();

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const trimmed = fields.map(({ name }) => [name, (values[name] ?? "").trim()]);
    run(() => props.onSubmit(Object.fromEntries(trimmed)));
  }

  return (
    <form onSubmit={submit} aria-busy={busy}>
      {fields.map((field) => (
        <Fragment key={field.name}>
          {field.kind === "secret" && <Steps values={values} />}
          <LoginField
            field={field}
            value={values[field.name] ?? ""}
            onChange={(value) => setValues({ ...values, [field.name]: value })}
          />
        </Fragment>
      ))}
      <p role="alert" className="error">
        {error}
      </p>
      <div className="actions">
        <button type="submit" className="button">
          {busy ? "Trying it…" : "Connect"}
        </button>
        <button type="button" className="button secondary" disabled={busy} onClick={props.onCancel}>
          Cancel
        </button>
      </div>
    </form>
  );
}

function LoginField(props: { field: Field; value: string; onChange: (value: string) => void }) {
  const { name, label, kind, placeholder } = props.field;
  const id = useId();
  const common = {
    id,
    name,
    placeholder,
    required: true,
    value: props.value,
    onChange: (event: ChangeEvent<HTMLInputElement>) => props.onChange(event.currentTarget.value),
  };
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      {kind === "address" ? (
        <input
          {...common}
          // The server completes an address without "https://", and a field for URLs refuses that.
          type="text"
          inputMode="url"
          autoCapitalize="none"
          autoCorrect="off"
        />
      ) : (
        <>
          <input
            {...common}
            type="password"
            // It is not the password of this site, so no password manager should fill it in or keep it.
            autoComplete="off"
            data-1p-ignore
            data-lpignore="true"
          />
          <p className="muted">It stays on your server, and nobody can read it there again.</p>
        </>
      )}
    </div>
  );
}
