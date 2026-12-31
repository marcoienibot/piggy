import { useSyncExternalStore } from "react";

/** Why a text could not even be stored in this browser, by its editor. */
const problems = new Map<object, string>();
/** Nothing shows any more what these could not store. */
const closed = new WeakSet<object>();
const listeners = new Set<() => void>();

/** Returns a function that closes it. */
export function openEditor(editor: object) {
  closed.delete(editor);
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

/** The user knows now that something is lost. */
export function forgetLost() {
  for (const editor of problems.keys()) {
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
  return useProblem(false);
}

/** The same if its editor is closed, so that it is too late to copy the text. */
export function useLost(): string | undefined {
  return useProblem(true);
}

function useProblem(isClosed: boolean) {
  return useSyncExternalStore(
    subscribe,
    () => [...problems].find(([editor]) => closed.has(editor) === isClosed)?.[1],
  );
}

function notify() {
  for (const listener of listeners) {
    listener();
  }
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}
