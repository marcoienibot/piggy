import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { setUnsaved } from "../sync/unsaved";

interface Stored<T> {
  value: T;
  version: number;
}

/**
 * Something the user edits. Shows what they type at once and stores every change. What is stored can
 * also change elsewhere, in another tab or on another device: that shows up here as soon as it is
 * certain that it does not replace something typed after it, or something that could not be stored.
 */
export function useEdited<T, Extra extends unknown[]>(
  stored: Stored<T>,
  save: (from: T, to: T, ...extra: Extra) => Promise<number>,
) {
  const [value, setValue] = useState(stored.value);
  const latest = useRef({
    ...stored,
    /** What the last save that worked has stored. */
    saved: stored.value,
    saving: 0,
    lastSave: Promise.resolve(true),
  });

  // A layout effect, so that no key can be pressed before the field shows the new value.
  useLayoutEffect(() => {
    const now = latest.current;
    // While a save is running, a newer version is about to arrive.
    if (now.saving === 0 && now.saved === now.value && stored.version > now.version) {
      now.version = stored.version;
      now.value = stored.value;
      now.saved = stored.value;
      setValue(stored.value);
    }
  }, [stored]);

  useEffect(() => () => setUnsaved(latest.current, null), []);

  /** Returns whether the change could be stored. */
  function edit(change: (current: T) => T, ...extra: Extra): Promise<boolean> {
    const now = latest.current;
    const to = change(now.value);
    now.value = to;
    setValue(to);
    now.saving++;
    // One after the other, so that each knows what is stored. After a failure, the next one also covers
    // what the failed one did not store.
    now.lastSave = now.lastSave.then(async () => {
      let problem: string | null = null;
      try {
        const version = await save(now.saved, to, ...extra);
        now.saved = to;
        now.version = Math.max(now.version, version);
      } catch (error) {
        problem = String(error);
      }
      setUnsaved(now, problem);
      now.saving--;
      return problem === null;
    });
    return now.lastSave;
  }

  return { value, edit };
}
