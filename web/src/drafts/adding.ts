import { useSyncExternalStore } from "react";

/** Files that this browser is still storing, by the id of the draft and of its post that gets them. */
const adding = new Set<{ draft: string; part: string }>();
const listeners = new Set<() => void>();

/** The draft only has the files once they are stored, which can take a while for a video. `add` does both. */
export async function whileAdding(draft: string, part: string, add: () => Promise<void>) {
  const files = { draft, part };
  adding.add(files);
  notify();
  try {
    await add();
  } finally {
    adding.delete(files);
    notify();
  }
}

/** Whether the draft does not have all files yet that the user has added, in any of its tabs. */
export function isAdding(draft: string) {
  return [...adding].some((files) => files.draft === draft);
}

/** For one post of the thread. */
export function useIsAdding(part: string) {
  return useSyncExternalStore(subscribe, () => [...adding].some((files) => files.part === part));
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
