import { useId, useState } from "react";
import { useAction } from "../useAction";

/** Something that the user can choose instead of typing it. */
export interface Choice {
  value: string;
  name: string;
  /** Such as "@acme". */
  detail: string;
}

export interface Found {
  choices: Choice[];
  /** Whether there cannot be another one. */
  isAll: boolean;
  /** Where the user can do something about it if theirs is missing. */
  link?: { label: string; address: string };
}

/** How to find the values for a field. */
export interface Search {
  /** For the button. */
  label: string;
  /** What to do if there are none. */
  nothing: string;
  /** What to do if one can be missing. */
  more: string;
  /** Gets what is in the form. */
  find: (login: Record<string, string>) => Promise<Found>;
}

/** Asks the server for the values that a field can have. Give it another key when they are not for this login any more. */
export function Choices(props: {
  search: Search;
  value: string;
  isDisabled: boolean;
  /** What is in the form now. */
  read: () => Record<string, string>;
  onChoose: (value: string) => void;
}) {
  const { search, value, isDisabled, read, onChoose } = props;
  const [found, setFound] = useState<Found>();
  const { busy, error, run } = useAction();
  const name = useId();

  function look() {
    run(async () => {
      setFound(undefined);
      setFound(await search.find(read()));
    });
  }

  return (
    <>
      <div className="actions">
        <button type="button" className="button secondary" disabled={isDisabled} onClick={look}>
          {busy ? "Looking…" : search.label}
        </button>
      </div>
      <p role="alert" className="error">
        {error}
      </p>
      <p role="status" className="muted">
        {found && describe(found, search)}
      </p>
      {found && found.choices.length > 0 && (
        <fieldset disabled={isDisabled}>
          <legend>Choose one</legend>
          <div className="chips">
            {found.choices.map((choice) => (
              <label key={choice.value} className="chip">
                <input
                  type="radio"
                  name={name}
                  checked={choice.value === value}
                  onChange={() => onChoose(choice.value)}
                />
                {choice.name} <span className="muted">{choice.detail}</span>
              </label>
            ))}
          </div>
        </fieldset>
      )}
      {found?.link && (
        <p>
          <a href={found.link.address} target="_blank" rel="noreferrer">
            {found.link.label}
          </a>
        </p>
      )}
    </>
  );
}

/** Also for people who do not see the list appear. */
function describe({ choices, isAll }: Found, { nothing, more }: Search): string {
  const amount = `Found ${choices.length}.`;
  if (!isAll) {
    return `${amount} ${more}`;
  }
  return choices.length === 0 ? nothing : amount;
}
