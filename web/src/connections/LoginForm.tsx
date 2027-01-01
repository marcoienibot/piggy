import {
  type ChangeEvent,
  Fragment,
  type ReactNode,
  type SubmitEvent,
  useEffect,
  useId,
  useRef,
  useState,
} from "react";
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
  /** For the button. */
  action?: string;
  onSubmit: (values: Values, signal: AbortSignal) => Promise<void>;
  onCancel: () => void;
}) {
  const { fields, Steps } = props.login;
  const [values, setValues] = useState(() => knownValues(fields, props.known ?? {}));
  // What the server found is for one login, so it goes away with that.
  const [login, setLogin] = useState(0);
  const { busy, error, run, clearError } = useAction();
  const firstSecret = fields.find(({ kind }) => kind === "secret");
  const form = useRef<HTMLFormElement>(null);
  const attempt = useRef<AbortController>(null);
  const alert = useRef<HTMLParagraphElement>(null);
  // After Enter, the focus is still in a field, and that can be the last thing on the screen. The settings scroll to that
  // field when the page gets higher. Observers run in the order in which they were made, so this one has the last word.
  useEffect(() => {
    if (error && alert.current) {
      const observer = new ResizeObserver(() => {
        // Only once: when the size of the window changes, the user can be looking at something else.
        observer.disconnect();
        // The user can be writing somewhere else by now. In Safari, nothing has the focus after a click on a button.
        const focused = document.activeElement;
        if (focused === document.body || form.current?.contains(focused)) {
          alert.current?.scrollIntoView({ block: "nearest" });
        }
      });
      observer.observe(alert.current);
      return () => observer.disconnect();
    }
  }, [error]);

  function read(): Values {
    const entered = new FormData(form.current ?? undefined);
    const login = fields
      .map((field) => ({ ...field, value: String(entered.get(field.name) ?? "").trim() }))
      .filter(({ value, isOptional }) => value || !isOptional);
    return Object.fromEntries(login.map(({ name, value }) => [name, value]));
  }

  function change({ name, kind, search }: Field, value: string) {
    clearError();
    if (kind !== "secret") {
      setValues({ ...values, [name]: value });
    }
    if (!search) {
      setLogin(login + 1);
    }
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    run(() => {
      attempt.current = new AbortController();
      return props.onSubmit(read(), attempt.current.signal);
    });
  }

  function cancel() {
    attempt.current?.abort();
    props.onCancel();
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
            onChange={(value) => change(field, value)}
          />
          {field.search && (
            <Choices
              key={login}
              search={field.search}
              value={values[field.name] ?? ""}
              isDisabled={busy}
              read={read}
              onChoose={(value) => change(field, value)}
            />
          )}
        </Fragment>
      ))}
      <p ref={alert} role="alert" className="error">
        {error}
      </p>
      <div className="actions">
        <button type="submit" className="button">
          {busy ? "Trying it…" : (props.action ?? "Connect")}
        </button>
        <button type="button" className="button secondary" onClick={cancel}>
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
  const { onChange } = props;
  const { name, label, kind, placeholder, isOptional = false } = props.field;
  const id = useId();
  const common = {
    id,
    name,
    placeholder,
    required: !isOptional,
    readOnly: props.isReadOnly,
    onChange: (event: ChangeEvent<HTMLInputElement>) => onChange(event.currentTarget.value),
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
          <p className="muted">It stays on your server, and no browser gets it back.</p>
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
        />
      )}
    </div>
  );
}
