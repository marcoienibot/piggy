import type { KnownPerson } from "./people";

/** The keyboard of a phone leaves little room below the cursor. */
function bringIntoView(element: HTMLElement | null) {
  element?.scrollIntoView({ block: "nearest" });
}

/** For the text field, which says who is highlighted. */
export function optionId(list: string, { id }: KnownPerson) {
  return `${list}-${id}`;
}

/** Below the cursor, over what is there, so that nothing on the page moves. */
export function Suggestions(props: {
  id: string;
  /** The text up to the cursor. */
  before: string;
  people: KnownPerson[];
  /** Whom Enter chooses. */
  highlighted?: KnownPerson;
  onChoose: (person: KnownPerson) => void;
}) {
  const { id, before, people, highlighted, onChoose } = props;
  return (
    <>
      {people.length > 0 && (
        <div className="people-to-tag">
          {/* Nobody sees it, but it has the lines of the field, and the list comes after the last one. */}
          <p aria-hidden="true" dir="auto">
            {before}
          </p>
          <div id={id} ref={bringIntoView} role="listbox" aria-label="People to tag">
            {people.map((person) => (
              <button
                key={person.id}
                id={optionId(id, person)}
                type="button"
                role="option"
                aria-selected={person === highlighted}
                ref={person === highlighted ? bringIntoView : null}
                // The field keeps the focus, and a phone its keyboard.
                tabIndex={-1}
                dir="auto"
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => onChoose(person)}
              >
                {person.name}
              </button>
            ))}
          </div>
        </div>
      )}
      <p role="status" className="visually-hidden">
        {people.length > 0 &&
          `${people.length === 1 ? "1 person" : `${people.length} people`} to tag. Choose with the arrow keys and Enter.`}
      </p>
    </>
  );
}
