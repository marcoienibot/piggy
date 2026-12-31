import init, {
  check,
  clean,
  find,
  form,
  isName,
  isOffered,
  network,
  sameAccounts,
  writeOut,
} from "piggy-rules";
import { useSyncExternalStore } from "react";

export type { Check, Field, Post as RulesPost, Problem, TextCount, Written } from "piggy-rules";

/**
 * What the platforms accept: the same code as on the server, from crates/rules. This is the only module
 * that knows that it is WebAssembly, which has to be loaded before it can be called.
 */
const rules = {
  check,
  clean,
  find,
  form,
  isName,
  isOffered,
  network,
  sameAccounts,
  writeOut,
};
export type Rules = typeof rules;

interface State {
  rules?: Rules;
  error?: string;
}

let state: State = {};
let started = false;
const listeners = new Set<() => void>();

export async function loadRules() {
  started = true;
  try {
    await init();
    state = { rules };
  } catch (error) {
    state = { error: String(error) };
  }
  for (const listener of listeners) {
    listener();
  }
}

/** Empty while the rules are loading. */
export function useRules(): State {
  return useSyncExternalStore(subscribe, () => state);
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  if (!started) {
    loadRules();
  }
  return () => listeners.delete(listener);
}
