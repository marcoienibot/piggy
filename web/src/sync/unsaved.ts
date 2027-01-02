import { useSyncExternalStore } from "react";

/** Why a text could not even be stored in this browser, by its editor. */
const problems = new Map<object, string>();
/** Nothing shows any more what these could not store. */
const closed = new WeakSet<object>();
type Lost = [editor: object, why: string][];
let lost: Lost = [];
const listeners = new Set<() => void>();

/** Returns a function that closes it. */
export function openEditor(editor: object) {
  if (closed.delete(editor)) {
    notify();
  }
  return () => {
    closed.add(editor);
    notify();
  };
}

export function setUnsaved(editor: object, problem: string | null) {
  if (problem === null) {
    problems.delete(editor);
  } else {
    problems.set(editor, problem);
  }
  notify();
}

/** The user knows about these now. One that is open again says it itself. */
export function forgetLost(known = lost) {
  for (const [editor] of known) {
    if (closed.has(editor)) {
      problems.delete(editor);
    }
  }
  notify();
}

/** Whether the user can take something for stored that is not. */
export function hasUnsaved() {
  return problems.size > 0;
}

/** The one thing that Piggy cannot get back, so the user has to know it wherever they are looking. */
export function useUnsaved(): string | undefined {
  return useSyncExternalStore(
    subscribe,
    () => [...problems].find(([editor]) => !closed.has(editor))?.[1],
  );
}

/** The same for editors that are closed, so that it is too late to copy their text. */
export function useLost(): Lost {
  return useSyncExternalStore(subscribe, () => lost);
}

function notify() {
  lost = [...problems].filter(([editor]) => closed.has(editor));
  for (const listener of listeners) {
    listener();
  }
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}
