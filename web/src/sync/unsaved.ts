import { useSyncExternalStore } from "react";

/** Why a text could not even be stored in this browser, by the editor that still shows it. */
const problems = new Map<object, string>();
const listeners = new Set<() => void>();

export function setUnsaved(editor: object, problem: string | null) {
  if (problem === null) {
    problems.delete(editor);
  } else {
    problems.set(editor, problem);
  }
  for (const listener of listeners) {
    listener();
  }
}

/** Whether the page shows something that is not stored. */
export function hasUnsaved() {
  return problems.size > 0;
}

/** The one thing that Piggy cannot get back, so the user has to know it wherever they are looking. */
export function useUnsaved(): string | undefined {
  return useSyncExternalStore(subscribe, () => problems.values().next().value);
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}
