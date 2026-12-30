import { useId, useState } from "react";
import { useAction } from "../useAction";

/** Something that the user can choose instead of typing it. */
export interface Choice {
  value: string;
  name: string;
  /** Such as "@acme". */
  detail: string;
}

/** How to find the values for a field. */
export interface Search {
  /** For the button. */
  label: string;
  /** What to do if there are none. */
  nothing: string;
  /** Gets what is in the form. */
  find: (login: Record<string, string>) => Promise<Choice[]>;
}

/** Asks the server for the values that a field can have. */
export function Choices(props: {
  search: Search;
  value: string;
  isDisabled: boolean;
  /** What is in the form now. */
  read: () => Record<string, string>;
  onChoose: (value: string) => void;
}) {
  const { search, value, isDisabled, read, onChoose } = props;
  const [found, setFound] = useState<Choice[]>();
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
        {found?.length === 0 && search.nothing}
      </p>
      {found && found.length > 0 && (
        <fieldset disabled={isDisabled}>
          <legend>Choose one</legend>
          <div className="chips">
            {found.map((choice) => (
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
    </>
  );
}
