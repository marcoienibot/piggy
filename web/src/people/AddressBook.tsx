import { type FormEvent, useEffect, useId, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { useLocation } from "react-router";
import { useChannels } from "../channels/useChannels";
import { Icon } from "../Icon";
import { useNotify } from "../Notice";
import { type Rules, useRules } from "../rules/useRules";
import { db, type PersonChanges } from "../sync/db";
import { newId } from "../sync/ids";
import { deletePerson, inOrder, savePerson } from "../sync/mutations";
import { inText, isSameName } from "./names";
import { describeTexts, type KnownPerson, usePeople } from "./people";

const NEW = "new";

/** The people whom the user tags, with who they are on every network. */
export function AddressBook() {
  const { rules } = useRules();
  const people = usePeople();
  const { hash } = useLocation();
  /** The person as they were before the edit. */
  const [editing, setEditing] = useState<KnownPerson | typeof NEW | undefined>(
    hash === "#address-book" ? NEW : undefined,
  );
  const notify = useNotify();
  if (!rules || !people) {
    return null;
  }

  function remove({ id, ...person }: KnownPerson, index: number) {
    focusOnEdit((people?.[index + 1] ?? people?.[index - 1])?.id);
    inOrder(() => deletePerson(db, id));
    notify({
      text: `${person.name} removed from the address book`,
      undo: () => inOrder(() => savePerson(db, id, { ...person, is_new: true })),
    });
  }

  function close() {
    flushSync(() => setEditing(undefined));
    focusOnEdit(editing === NEW ? NEW : editing?.id);
  }

  return (
    <section className="panel">
      <h2>Address book</h2>
      <p>
        Write <strong>{inText("Alice Rossi")}</strong> in a post, and every network gets what you
        have here for them: their handle, or other words where they have none.
      </p>
      <ul className="editable">
        {people.map((person, index) => (
          <li key={person.id}>
            {editing !== NEW && editing?.id === person.id ? (
              <PersonForm {...{ rules, people }} person={editing} onClose={close} />
            ) : (
              <>
                <div>
                  <strong dir="auto">{person.name}</strong>
                  <p className="muted">{summaryOf(person, rules)}</p>
                </div>
                <button
                  type="button"
                  className="icon-button"
                  id={`person-${person.id}`}
                  aria-label={`Edit ${person.name}`}
                  onClick={() => setEditing(person)}
                >
                  <Icon path="M4 20h4L19 9l-4-4L4 16zM13 7l4 4" />
                </button>
                <button
                  type="button"
                  className="icon-button"
                  aria-label={`Remove ${person.name}`}
                  onClick={() => remove(person, index)}
                >
                  <Icon path="M6 6l12 12M18 6 6 18" />
                </button>
              </>
            )}
          </li>
        ))}
      </ul>
      {editing === NEW ? (
        <PersonForm {...{ rules, people }} onClose={close} />
      ) : (
        <button
          type="button"
          id={`person-${NEW}`}
          className="button secondary"
          onClick={() => setEditing(NEW)}
        >
          Add somebody
        </button>
      )}
    </section>
  );
}

/** Without an id, it is the button that adds somebody. While a form is open, it is its first field. */
function focusOnEdit(id = NEW) {
  document.getElementById(`person-${id}`)?.focus();
}

function summaryOf({ texts }: KnownPerson, rules: Rules) {
  const known = Object.entries(texts).map(([id, text]) => ({ text, network: nameOf(id, rules) }));
  return known.length > 0 ? describeTexts(known) : "Only the name, everywhere";
}

function nameOf(network: string, rules: Rules) {
  return rules.network(network).name ?? network;
}

function PersonForm(props: {
  rules: Rules;
  people: KnownPerson[];
  /** As they were when the form opened. */
  person?: KnownPerson;
  onClose: () => void;
}) {
  const { rules, people, person, onClose } = props;
  const [name, setName] = useState(person?.name ?? "");
  const [texts, setTexts] = useState(person?.texts ?? {});
  const [error, setError] = useState("");
  const id = useId();
  const nameId = `person-${person?.id ?? NEW}`;
  const networks = useNetworks(rules, person);
  const first = useRef<HTMLInputElement>(null);
  useEffect(() => first.current?.focus(), []);

  async function submit(event: FormEvent) {
    event.preventDefault();
    const chosen = name.trim();
    const problem = problemWith(chosen, rules, people, person);
    if (problem) {
      setError(problem);
      first.current?.focus();
      return;
    }
    try {
      const changes = changesOf(person, chosen, texts);
      if (changes) {
        await inOrder(() => savePerson(db, person?.id ?? newId(), changes));
      }
      onClose();
    } catch (error) {
      setError(`This browser could not store it. (${error})`);
    }
  }

  const isRenamed = person && name.trim() && !isSameName(name.trim(), person.name);
  return (
    <form onSubmit={submit}>
      <div className="field">
        <label htmlFor={nameId}>Name</label>
        <input
          ref={first}
          id={nameId}
          value={name}
          onChange={(event) => setName(event.currentTarget.value)}
          maxLength={100}
          autoComplete="off"
        />
        <p role="status" className="muted">
          {isRenamed &&
            `Drafts that have ${inText(person.name)} keep the old name. Change it there too.`}
        </p>
      </div>
      <p className="muted">
        {networks.length > 0
          ? "Where you write nothing, Piggy writes the name. LinkedIn and Facebook make no tag out of a text, so other words are best there."
          : "Connect an account first, to write who they are there. Until then, Piggy writes the name."}
      </p>
      {networks.map(({ id: network, name, example_tag }) => (
        <div key={network} className="field">
          <label htmlFor={`${id}-${network}`}>{name ?? network}</label>
          <input
            id={`${id}-${network}`}
            value={texts[network] ?? ""}
            onChange={({ currentTarget: { value } }) => setTexts({ ...texts, [network]: value })}
            maxLength={200}
            autoComplete="off"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            aria-describedby={example_tag && `${id}-${network}-example`}
          />
          {example_tag && (
            <p id={`${id}-${network}-example`} className="muted">
              Such as {example_tag}
            </p>
          )}
        </div>
      ))}
      <p role="alert" className="error">
        {error}
      </p>
      <div className="actions">
        <button type="submit" className="button">
          Save
        </button>
        <button type="button" className="button secondary" onClick={onClose}>
          Cancel
        </button>
      </div>
    </form>
  );
}

/** Those of the channels, and those that the person has a text for. */
function useNetworks(rules: Rules, person?: KnownPerson) {
  const channels = [...(useChannels()?.values() ?? [])].filter(({ state }) => state !== "gone");
  const platforms = [
    ...channels.map(({ platform }) => platform),
    ...Object.keys(person?.texts ?? {}),
  ];
  const networks = platforms.map(rules.network).map((network) => [network.id, network] as const);
  return [...new Map(networks).values()].sort((a, b) =>
    (a.name ?? a.id).localeCompare(b.name ?? b.id),
  );
}

function problemWith(name: string, rules: Rules, people: KnownPerson[], person?: KnownPerson) {
  if (!name) {
    return "Write their name.";
  }
  if (!rules.isName(name)) {
    return "A name starts with a letter or a digit, and has none of these: { } =";
  }
  const isTaken = people.some((other) => other.id !== person?.id && isSameName(other.name, name));
  return isTaken && `There is already somebody called “${name}” in your address book.`;
}

/** Only what the user changed, so that the rest can still change on another device. */
function changesOf(
  person: KnownPerson | undefined,
  name: string,
  texts: Record<string, string>,
): PersonChanges | undefined {
  const changed = Object.entries(texts)
    .map(([network, text]) => [network, text.trim()] as const)
    .filter(([network, text]) => text !== (person?.texts[network] ?? ""));
  const isRenamed = name !== person?.name;
  if (!isRenamed && changed.length === 0) {
    return undefined;
  }
  return {
    is_new: !person,
    ...(isRenamed && { name }),
    texts: Object.fromEntries(changed.map(([network, text]) => [network, text || null])),
  };
}
