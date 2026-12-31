import type { KnownPerson } from "./people";

/** The keyboard of a phone leaves little room below the cursor. */
function bringIntoView(list: HTMLElement | null) {
  list?.scrollIntoView({ block: "nearest" });
}

/** Below the cursor, over what is there, so that nothing on the page moves. */
export function Suggestions(props: {
  /** The text up to the cursor. */
  before: string;
  people: KnownPerson[];
  onChoose: (person: KnownPerson) => void;
}) {
  const { before, people, onChoose } = props;
  return (
    <>
      {people.length > 0 && (
        <div className="people-to-tag">
          {/* Nobody sees it, but it has the lines of the field, and the list comes after the last one. */}
          <p aria-hidden="true" dir="auto">
            {before}
          </p>
          <ul ref={bringIntoView} aria-label="People to tag">
            {people.map((person) => (
              <li key={person.id}>
                <button
                  type="button"
                  dir="auto"
                  // The field keeps the focus, and a phone its keyboard.
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => onChoose(person)}
                >
                  {person.name}
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}
      <p role="status" className="visually-hidden">
        {people.length > 0 &&
          `${people.length === 1 ? "1 person" : `${people.length} people`} to tag. Press Tab to choose.`}
      </p>
    </>
  );
}
