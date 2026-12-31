import { useEffect, useEffectEvent, useRef } from "react";
import { useNavigate } from "react-router";
import { areOn, nameOf, SHORTCUTS } from "./shortcuts";

/** How long the first of two keys waits for the second one. */
const WAIT_MS = 1_500;

/** Where letters and an undo are for the field itself. The people to tag belong to the text field above them. */
const FIELDS = `input:not([type="checkbox"], [type="radio"]), textarea, select,
  [contenteditable]:not([contenteditable="false"]), .people-to-tag`;

export function useShortcuts(showList: () => void) {
  const navigate = useNavigate();
  /** The first of two keys. */
  const first = useRef({ key: "", until: 0 });
  /** Where the focus was when the last key went down that does something there. */
  const pressedOn = useRef<EventTarget>(null);
  /** The key that a shortcut has used, until it goes down again. By its place, because Shift changes what it writes. */
  const used = useRef<string>(null);

  /** Like the links of the menu, it does not add the same page to the history again. */
  function go(to: string) {
    navigate(to, { replace: location.href === location.origin + to });
  }

  const onKeyDown = useEffectEvent((event: KeyboardEvent) => {
    // The autofill of Chrome sends events without one.
    if (!event.key) {
      return;
    }
    // A key that is held down only counts where it was pressed. A shortcut can have put the focus into a text field since
    // then, and a dialog that was closed gives it back to any button. Tab and the arrows are there to move it, and an undo
    // goes on in the field that it changes. But what a shortcut has used is for nothing else.
    const isForFocused = event.key === "Enter" || nameOf(event).length === 1;
    if (event.repeat) {
      if (event.code === used.current || (isForFocused && event.target !== pressedOn.current)) {
        event.preventDefault();
      }
      return;
    }
    if (event.code === used.current) {
      used.current = null;
    }
    if (isForFocused) {
      pressedOn.current = event.target;
    }
    const { key: before, until } = first.current;
    first.current = { key: "", until: 0 };
    if (event.defaultPrevented || event.isComposing || event.altKey) {
      return;
    }
    const key = nameOf(event);
    if (!isMeant(key)) {
      return;
    }
    const shortcut = (Date.now() < until && find(`${before} ${key}`)) || find(key);
    if (shortcut) {
      if (shortcut.run({ go, showList }) !== false) {
        event.preventDefault();
        used.current = event.code;
      }
    } else if (SHORTCUTS.some(({ keys }) => keys.startsWith(`${key} `))) {
      first.current = { key, until: Date.now() + WAIT_MS };
    }
  });

  useEffect(() => {
    // After the app itself, which can have a use of its own for a key.
    const listen = (event: KeyboardEvent) => onKeyDown(event);
    document.addEventListener("keydown", listen);
    return () => document.removeEventListener("keydown", listen);
  }, []);
}

function find(keys: string) {
  return SHORTCUTS.find((shortcut) => shortcut.keys === keys);
}

function isMeant(key: string) {
  if (document.querySelector("dialog[open]")) {
    return false;
  }
  const focused = document.activeElement;
  if (key === "Ctrl+Enter") {
    // The browser opens a link in a new tab.
    return !focused?.closest("a");
  }
  return (key.startsWith("Ctrl+") || areOn()) && !focused?.closest(FIELDS);
}
