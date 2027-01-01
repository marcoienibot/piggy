import {
  type FocusEvent,
  type KeyboardEvent,
  type SyntheticEvent,
  useId,
  useRef,
  useState,
} from "react";
import { isChanging } from "../drafts/changeField";
import { hasModifier } from "../keyboard";
import { inText, startedName } from "./names";
import { type KnownPerson, usePeople } from "./people";
import { optionId } from "./Suggestions";

const MAX_SUGGESTIONS = 6;

/** Finds the people whose name the user is writing in a text field, and puts one of them there. */
export function useTagging(onText: (text: string) => void) {
  const people = usePeople();
  const box = useRef<HTMLDivElement>(null);
  const listId = useId();
  /** The field in which the user has put the cursor somewhere. A browser starts at the first letter. */
  const used = useRef<HTMLTextAreaElement>(null);
  /** The text up to the cursor, the start of a name at its end, and the person that the arrow keys are at. */
  const [started, setStarted] = useState<{
    before: string;
    typed: string;
    highlighted?: string;
  } | null>(null);
  const isMeant = ({ name }: KnownPerson) =>
    started && name.toLowerCase().startsWith(started.typed.toLowerCase());
  const suggestions = people?.filter(isMeant).slice(0, MAX_SUGGESTIONS) ?? [];
  const isOpen = suggestions.length > 0;
  // Nobody at first: a handle such as "@alice" can stay as it is, and Enter is a new line after it.
  const highlighted = suggestions.find(({ id }) => id === started?.highlighted);

  const fieldIn = () => box.current?.querySelector("textarea") as HTMLTextAreaElement;

  function look() {
    const { value, selectionStart, selectionEnd } = fieldIn();
    const before = value.slice(0, selectionStart);
    const name = selectionStart === selectionEnd && startedName(value, selectionStart);
    setStarted((started) => {
      if (!name) {
        return null;
      }
      // The same person stays highlighted until the text changes.
      return started?.before === before ? started : { before, typed: name.typed };
    });
  }

  function replace(start: number, end: number, words: string) {
    const field = fieldIn();
    // First, so that the change is one that the browser can undo.
    field.focus();
    onText(field.value.slice(0, start) + words + field.value.slice(end));
    field.setSelectionRange(start + words.length, start + words.length);
    look();
  }

  function choose({ name }: KnownPerson) {
    const { value, selectionStart } = fieldIn();
    const place = startedName(value, selectionStart);
    if (place) {
      replace(place.start, place.end, inText(name));
    }
  }

  function press(event: KeyboardEvent) {
    const { key, nativeEvent } = event;
    // Some languages need the same keys to put a word together.
    if (!isOpen || hasModifier(event) || nativeEvent.isComposing) {
      return;
    }
    const step = { ArrowDown: 1, ArrowUp: -1 }[key];
    if (step) {
      // From the text, the way up leads to the last one.
      const from = highlighted ? suggestions.indexOf(highlighted) : Math.min(-step, 0);
      const next = suggestions.at((from + step) % suggestions.length);
      setStarted(started && { ...started, highlighted: next?.id });
    } else if (highlighted && (key === "Enter" || key === "Tab")) {
      choose(highlighted);
    } else if (key === "Escape") {
      setStarted(null);
    } else {
      return;
    }
    event.preventDefault();
  }

  return {
    /** For the element around the field and the suggestions. */
    box: {
      ref: box,
      onSelect: ({ nativeEvent }: SyntheticEvent) => {
        used.current = fieldIn();
        // It can be the Escape that has closed the list.
        if (nativeEvent.defaultPrevented) {
          return;
        }
        if (isOpen) {
          look();
        } else {
          // The arrow keys can also pass a name, and a list that opened then would stop them. Nor may one open later for
          // a place that the cursor has left. After a letter, it is still where the name was typed.
          const { value, selectionStart, selectionEnd } = fieldIn();
          const before = selectionStart === selectionEnd && value.slice(0, selectionStart);
          setStarted((started) => (started?.before === before ? started : null));
        }
      },
      onClick: look,
      onKeyDown: press,
      // After a change by a script, the cursor is not at its place yet.
      onInput: () => (isChanging(fieldIn()) ? setStarted(null) : look()),
      onBlur: ({ currentTarget, relatedTarget }: FocusEvent) => {
        if (!currentTarget.contains(relatedTarget)) {
          setStarted(null);
        }
      },
    },
    /** The focus stays in the field, so it says who is highlighted. */
    field: isOpen
      ? {
          "aria-autocomplete": "list" as const,
          "aria-controls": listId,
          "aria-activedescendant": highlighted && optionId(listId, highlighted),
        }
      : {},
    list: {
      id: listId,
      before: started?.before ?? "",
      people: suggestions,
      highlighted,
      onChoose: choose,
    },
    isEmpty: people?.length === 0,
    /** Writes the `@` for the user. */
    start() {
      const field = fieldIn();
      const { value, selectionEnd } = field;
      const cursor = used.current === field ? selectionEnd : value.length;
      // The user can have closed the list, or not seen it.
      if (startedName(value, cursor)?.typed === "") {
        field.focus();
        field.setSelectionRange(cursor, cursor);
        look();
        return;
      }
      const isInWord = /\S/.test(value.charAt(cursor - 1));
      replace(cursor, cursor, isInWord ? " @" : "@");
    },
  };
}
