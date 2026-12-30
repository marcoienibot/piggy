import { Fragment, type ReactNode, type SubmitEvent, useId, useRef, useState } from "react";
import { useAction } from "../useAction";
import { Choices, type Search } from "./Choices";

export interface Field {
  /** As the server calls it. */
  name: string;
  label: string;
  kind: "text" | "address" | "secret";
  placeholder?: string;
  /** The server does not get it if it is empty. */
  isOptional?: boolean;
  /** The server can find the values that the user can choose. */
  search?: Search;
}

export type Values = Record<string, string>;

/** What it takes to use a service or an account. */
export interface Login {
  fields: Field[];
  /** How the user gets the secrets. They come right before the first one. `values` has what is not secret. */
  Steps: (props: { values: Values }) => ReactNode;
}

/** The server tries the login first. If it does not work, whatever was there before stays. */
export function LoginForm(props: {
  login: Login;
  /** What the server has already, by the names of the fields. It never sends a secret. */
  known?: object | null;
  onSubmit: (values: Values) => Promise<void>;
  onCancel: () => void;
}) {
  const { fields, Steps } = props.login;
  const [values, setValues] = useState(() => knownValues(fields, props.known ?? {}));
  const { busy, error, run } = useAction();
  const firstSecret = fields.find(({ kind }) => kind === "secret");
  const form = useRef<HTMLFormElement>(null);

  function read(): Values {
    const entered = new FormData(form.current ?? undefined);
    const login = fields
      .map((field) => ({ ...field, value: String(entered.get(field.name) ?? "").trim() }))
      .filter(({ value, isOptional }) => value || !isOptional);
    return Object.fromEntries(login.map(({ name, value }) => [name, value]));
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    run(() => props.onSubmit(read()));
  }

  return (
    <form ref={form} onSubmit={submit} aria-busy={busy}>
      {fields.map((field) => (
        <Fragment key={field.name}>
          {field === firstSecret && <Steps values={values} />}
          <LoginField
            field={field}
            value={values[field.name] ?? ""}
            isReadOnly={busy}
            onChange={(value) => setValues({ ...values, [field.name]: value })}
          />
          {field.search && (
            <Choices
              search={field.search}
              value={values[field.name] ?? ""}
              isDisabled={busy}
              read={read}
              onChoose={(value) => setValues({ ...values, [field.name]: value })}
            />
          )}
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

function knownValues(fields: Field[], known: object): Values {
  const names = fields.filter(({ kind }) => kind !== "secret").map(({ name }) => name);
  return Object.fromEntries(
    Object.entries(known).filter(([name, value]) => value && names.includes(name)),
  );
}

function LoginField(props: {
  field: Field;
  value: string;
  /** Unlike a disabled one, it keeps the focus. */
  isReadOnly: boolean;
  onChange: (value: string) => void;
}) {
  const { name, label, kind, placeholder, isOptional = false } = props.field;
  const id = useId();
  const common = {
    id,
    name,
    placeholder,
    required: !isOptional,
    readOnly: props.isReadOnly,
    // It is not the login of this site, so no password manager should fill it in or keep it.
    autoComplete: "off",
    "data-1p-ignore": true,
    "data-lpignore": "true",
  };
  return (
    <div className="field">
      <label htmlFor={id}>{isOptional ? `${label} (optional)` : label}</label>
      {kind === "secret" ? (
        <>
          {/* React would write a value that it controls into the HTML. */}
          <input {...common} type="password" />
          <p className="muted">It stays on your server, and nobody can read it there again.</p>
        </>
      ) : (
        <input
          {...common}
          // The server completes an address without "https://", and a field for URLs refuses that.
          type="text"
          inputMode={kind === "address" ? "url" : undefined}
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          value={props.value}
          onChange={(event) => props.onChange(event.currentTarget.value)}
        />
      )}
    </div>
  );
}
