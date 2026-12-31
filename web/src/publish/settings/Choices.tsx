import { type ReactNode, useRef } from "react";
import { Icon } from "../../Icon";
import type { Settings } from "../../sync/db";
import { type Option, optionsOf } from "./lookups";
import { Select } from "./Select";
import type { ControlProps } from "./SettingField";
import { useLookup } from "./useLookup";

/** A choice such as a board. The service has the list. */
export function ChoiceFromTool(props: ControlProps) {
  const { id, value, change, field } = props;
  const { options, problem } = useOptions(props);
  const selected = value === undefined || value === null ? "" : String(value);
  return (
    <>
      <Select
        id={id}
        value={selected}
        required={field.required}
        options={options}
        onChange={(chosen) =>
          // Some ids are numbers, and a `select` only knows text.
          change(options.find((option) => String(option.value) === chosen)?.value ?? null)
        }
      />
      {problem}
    </>
  );
}

/** Several choices, such as tags. */
export function ChoicesFromTool(props: ControlProps) {
  const { id, value, change, field } = props;
  const { options, problem } = useOptions(props);
  const select = useRef<HTMLDivElement>(null);
  const items: unknown[] = Array.isArray(value) ? value : [];
  const hasIds = field.lookup?.several === "ids";
  const idOf = (item: unknown) => (hasIds ? item : (item as Settings | null)?.value);
  const chosen = items.map(idOf);
  const nameOf = (item: unknown) =>
    options.find((option) => option.value === idOf(item))?.label ??
    String((hasIds ? null : (item as Settings).label) ?? idOf(item));

  function add(text: string | null) {
    const option = options.find(({ value }) => String(value) === text);
    if (option) {
      change([...items, hasIds ? option.value : option]);
    }
  }

  function remove(item: unknown) {
    const rest = items.filter((other) => other !== item);
    change(rest.length > 0 ? rest : null);
    // The button that had the focus is gone.
    select.current?.querySelector("select")?.focus();
  }

  return (
    <div ref={select} className="field">
      {items.length > 0 && (
        <ul className="chips">
          {items.map((item) => (
            <li key={String(idOf(item))} className="chip">
              {nameOf(item)}
              <button
                type="button"
                className="icon-button"
                aria-label={`Remove ${nameOf(item)}`}
                onClick={() => remove(item)}
              >
                <Icon path="M6 6l12 12M18 6 6 18" />
              </button>
            </li>
          ))}
        </ul>
      )}
      <Select
        id={id}
        value=""
        required
        options={options.filter((option) => !chosen.includes(option.value))}
        onChange={add}
      />
      {problem}
    </div>
  );
}

function useOptions({ id, field, channel, place }: ControlProps): {
  options: Option[];
  problem: ReactNode;
} {
  const { tool, needs } = field.lookup ?? {};
  const needed = needs && place.post.variants[channel.id]?.settings[needs[1]];
  const data = needs ? { [needs[0]]: String(needed ?? "") } : {};
  const isReady = !needs || Boolean(needed);
  const { output, error, retry } = useLookup(channel.id, isReady ? tool : undefined, data);
  const options = field.options ?? optionsOf(output);
  let problem: ReactNode = null;
  if (error) {
    const retryFromSelect = () => {
      // The button goes away.
      document.getElementById(id)?.focus();
      retry();
    };
    problem = <LookupError error={error} onRetry={retryFromSelect} />;
  } else if (tool && isReady && output === undefined) {
    problem = <p className="muted">Loading the choices…</p>;
  } else if (isReady && options.length === 0) {
    problem = <p className="muted">There is nothing to choose from in this account.</p>;
  }
  return { options, problem };
}

export function LookupError({ error, onRetry }: { error: string; onRetry: () => void }) {
  return (
    <div className="actions">
      <p role="alert" className="error">
        {error}
      </p>
      <button type="button" className="button secondary" onClick={onRetry}>
        Try again
      </button>
    </div>
  );
}
