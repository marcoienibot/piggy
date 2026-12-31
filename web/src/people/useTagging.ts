import { type FocusEvent, type KeyboardEvent, useRef, useState } from "react";
import { inText, startedName } from "./names";
import { type KnownPerson, usePeople } from "./people";

const MAX_SUGGESTIONS = 6;

/** Finds the people whose name the user is writing in a text field, and puts one of them there. */
export function useTagging(onText: (text: string) => void) {
  const people = usePeople();
  const box = useRef<HTMLDivElement>(null);
  /** The field in which the user has put the cursor somewhere. A browser starts at the first letter. */
  const used = useRef<HTMLTextAreaElement>(null);
  /** The text up to the cursor, and the start of a name at its end. */
  const [started, setStarted] = useState<{ before: string; typed: string } | null>(null);
  const isMeant = ({ name }: KnownPerson) =>
    started && name.toLowerCase().startsWith(started.typed.toLowerCase());

  const fieldIn = () => box.current?.querySelector("textarea") as HTMLTextAreaElement;

  function look() {
    const field = fieldIn();
    used.current = field;
    const { value, selectionStart, selectionEnd } = field;
    const name = selectionStart === selectionEnd && startedName(value, selectionStart);
    setStarted(name ? { before: value.slice(0, selectionStart), typed: name.typed } : null);
  }

  function replace(start: number, end: number, words: string) {
    const field = fieldIn();
    // First, so that the change is one that the browser can undo.
    field.focus();
    onText(field.value.slice(0, start) + words + field.value.slice(end));
    field.setSelectionRange(start + words.length, start + words.length);
    look();
  }

  return {
    /** For the element around the field and the suggestions. */
    box: {
      ref: box,
      onSelect: look,
      onKeyDown: ({ key }: KeyboardEvent) => {
        if (key === "Escape" && started) {
          fieldIn().focus();
          setStarted(null);
        }
      },
      onBlur: ({ currentTarget, relatedTarget }: FocusEvent) => {
        if (!currentTarget.contains(relatedTarget)) {
          setStarted(null);
        }
      },
    },
    before: started?.before ?? "",
    suggestions: people?.filter(isMeant).slice(0, MAX_SUGGESTIONS) ?? [],
    isEmpty: people?.length === 0,
    /** Writes the `@` for the user. */
    start() {
      const field = fieldIn();
      const { value, selectionEnd } = field;
      const cursor = used.current === field ? selectionEnd : value.length;
      const isInWord = /\S/.test(value.charAt(cursor - 1));
      replace(cursor, cursor, isInWord ? " @" : "@");
    },
    choose({ name }: KnownPerson) {
      const { value, selectionStart } = fieldIn();
      const place = startedName(value, selectionStart);
      if (place) {
        replace(place.start, place.end, inText(name));
      }
    },
  };
}
